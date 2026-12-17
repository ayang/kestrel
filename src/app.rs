//! The egui desktop application: launcher overlay, settings, workflow runtime
//! orchestration and background helpers.

use std::collections::{BTreeMap, HashMap, HashSet};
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

use crate::config::Config;
use crate::fileindex::{self, FileIndex, IndexConfig};
use crate::ipc::{self, IpcMessage};
use crate::model::{Action, ItemKind, LauncherItem, SettingsTab, WorkflowResultItem};
use crate::platform::apps::{self, AppEntry};
use crate::platform::clipboard::{self, ClipboardHistory};
use crate::platform::hotkey::{self, HotkeyService, HotkeyStatus};
use crate::platform::{open, paths, system};
use crate::search::{self, core_search};
use crate::theme::{self, Theme, ACCENTS};
use crate::usage::UsageStore;
use crate::util::{expand_tilde, now_unix, truncate_chars};
use crate::workflows::engine::{self, ChainOutcome, Effect, FilterOutcome};
use crate::workflows::importer::{self, ImportReport};
use crate::workflows::model::{ArgumentMode, Object, ScriptFilter, Workflow};
use crate::workflows::WorkflowManager;
use crate::{fonts, icons};

pub const COMPACT_WINDOW_SIZE: [f32; 2] = [620.0, 108.0];
pub const LAUNCHER_WINDOW_SIZE: [f32; 2] = [760.0, 580.0];
const COMPACT_SIZE: Vec2 = Vec2::new(620.0, 108.0);
const LAUNCHER_SIZE: Vec2 = Vec2::new(760.0, 580.0);
const SETTINGS_SIZE: Vec2 = Vec2::new(960.0, 740.0);
const ROW_HEIGHT: f32 = 60.0;
const FOOTER_HEIGHT: f32 = 26.0;
const CONTROL_HEIGHT: f32 = 34.0;
const MAX_WORKFLOW_LOGS: usize = 80;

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

    fn trigger_settings(&self) {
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
}

#[derive(Debug)]
enum WfEvent {
    Filter {
        request_id: u64,
        workflow_id: String,
        node_id: String,
        outcome: FilterOutcome,
    },
    Action {
        outcome: ChainOutcome,
    },
}

struct PendingFilter {
    request_id: u64,
    workflow_id: String,
    node_id: String,
    keyword: String,
    query: String,
    due: Option<Instant>,
    spawned: bool,
    variables: BTreeMap<String, String>,
}

struct ActiveWorkflow {
    workflow_id: String,
    object_id: String,
    keyword: String,
    raw_items: Vec<WorkflowResultItem>,
    variables: BTreeMap<String, String>,
    waiting: bool,
    loaded: bool,
    error: Option<String>,
    typed: String,
    attempted_query: String,
}

impl ActiveWorkflow {
    fn new(workflow_id: &str, object_id: &str, keyword: &str) -> Self {
        Self {
            workflow_id: workflow_id.to_string(),
            object_id: object_id.to_string(),
            keyword: keyword.to_string(),
            raw_items: Vec::new(),
            variables: BTreeMap::new(),
            waiting: false,
            loaded: false,
            error: None,
            typed: String::new(),
            attempted_query: String::new(),
        }
    }

    fn matches(&self, workflow_id: &str, object_id: &str) -> bool {
        self.workflow_id == workflow_id && self.object_id == object_id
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
}

pub struct KestrelApp {
    config: Config,
    apps: Vec<AppEntry>,
    files: FileIndex,
    workflows: WorkflowManager,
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
    input_focus_pending: bool,

    in_settings: bool,
    settings_tab: SettingsTab,
    settings_hotkey: String,
    settings_roots: String,
    settings_message: Option<SettingsMessage>,
    workflow_import_path: String,
    confirm_remove: Option<String>,

    wake: Arc<Wake>,
    hotkey: HotkeyService,
    pending_portal_hotkey: Option<String>,
    _ipc_listener: Option<ipc::Listener>,
    _clipboard_thread: Option<JoinHandle<()>>,
    clipboard_rx: Receiver<String>,

    file_rx: Receiver<FileEvent>,
    file_tx: Sender<FileEvent>,
    file_job_id: u64,
    file_indexing: bool,
    file_progress: usize,
    file_error: Option<String>,

    wf_tx: Sender<WfEvent>,
    wf_rx: Receiver<WfEvent>,
    active_workflow: Option<ActiveWorkflow>,
    pending_filter: Option<PendingFilter>,
    next_request_id: u64,
    current_request_id: u64,
    pending_action: Option<String>,
    workflow_logs: Vec<String>,

    hidden: bool,
    hidden_focus_lost: bool,
    compact_window: bool,
    positioned: bool,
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
        let apps = apps::scan_applications();
        let mut usage = UsageStore::load();
        usage.prune(5_000);
        let mut clipboard = ClipboardHistory::load();
        clipboard.enforce(
            now_unix(),
            config.clipboard_limit,
            config.clipboard_retention_days,
        );
        let workflows = WorkflowManager::load();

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

        let (wf_tx, wf_rx) = unbounded();
        let (file_tx, file_rx) = unbounded();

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
                    ipc::PORT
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
            let tray_settings: Arc<dyn Fn() + Send + Sync> =
                Arc::new(move || wake_settings.trigger_settings());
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
        if let Some(message) = tray_error {
            global_notice = Some(match global_notice {
                Some(existing) => format!("{existing}\n{message}"),
                None => message,
            });
        }

        let now = Instant::now();
        let settings_hotkey = config.hotkey.clone();
        let settings_roots = config.file_roots.join("\n");
        let mut app = Self {
            config,
            apps,
            files: FileIndex::default(),
            workflows,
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
            input_focus_pending: true,
            in_settings: false,
            settings_tab: SettingsTab::General,
            settings_hotkey,
            settings_roots,
            settings_message: None,
            workflow_import_path: String::new(),
            confirm_remove: None,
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
            wf_tx,
            wf_rx,
            active_workflow: None,
            pending_filter: None,
            next_request_id: 0,
            current_request_id: 0,
            pending_action: None,
            workflow_logs: Vec::new(),
            hidden: false,
            hidden_focus_lost: false,
            compact_window: true,
            positioned: false,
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
        app.start_file_index(&ctx, true);
        app.update_results(&ctx);
        app
    }

    // -----------------------------------------------------------------------
    // Background services
    // -----------------------------------------------------------------------

    fn start_file_index(&mut self, ctx: &Context, use_cache: bool) {
        self.file_job_id = self.file_job_id.wrapping_add(1);
        let job = self.file_job_id;
        self.file_indexing = true;
        self.file_progress = 0;
        self.file_error = None;
        let config = self.config.clone();
        let tx = self.file_tx.clone();
        let ctx = ctx.clone();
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
            });
        if let Err(error) = spawned {
            self.file_indexing = false;
            self.file_error = Some(format!("Could not start the file indexer: {error}"));
        }
    }

    fn poll_file_events(&mut self, ctx: &Context) {
        let mut refresh = false;
        while let Ok(event) = self.file_rx.try_recv() {
            match event {
                FileEvent::CacheLoaded { job, index } => {
                    if job == self.file_job_id {
                        self.files = index;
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
                        self.files = index;
                        refresh = true;
                    }
                }
            }
        }
        if refresh && !self.in_settings {
            self.update_results(ctx);
        }
    }

    fn poll_clipboard_events(&mut self, ctx: &Context) {
        let mut changed = false;
        while let Ok(text) = self.clipboard_rx.try_recv() {
            if self.config.clipboard_enabled {
                let now = now_unix();
                if self.clipboard.add(
                    text,
                    now,
                    self.config.clipboard_limit,
                    self.config.clipboard_retention_days,
                ) {
                    changed = true;
                }
            }
        }
        if changed {
            let _ = self.clipboard.save();
            if !self.in_settings {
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
                    let message = format!("Wayland shortcut active: {trigger}");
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

    fn poll_workflow_events(&mut self, ctx: &Context) {
        let mut refresh = false;
        while let Ok(event) = self.wf_rx.try_recv() {
            match event {
                WfEvent::Filter {
                    request_id,
                    workflow_id,
                    node_id,
                    outcome,
                } => {
                    let label = self
                        .workflows
                        .by_id(&workflow_id)
                        .map(|workflow| workflow.name.clone())
                        .unwrap_or_else(|| workflow_id.clone());
                    self.append_workflow_logs(&label, &outcome.logs);
                    let matches_pending = self.pending_filter.as_ref().is_some_and(|pending| {
                        pending.request_id == request_id
                            && pending.workflow_id == workflow_id
                            && pending.node_id == node_id
                    });
                    if request_id != self.current_request_id || !matches_pending {
                        continue;
                    }
                    self.pending_filter = None;
                    if outcome.error.is_some() {
                        self.append_workflow_log(format!(
                            "[{label}] error: {}",
                            outcome.error.clone().unwrap_or_default()
                        ));
                    }
                    if let Some(active) = self.active_workflow.as_mut() {
                        if active.matches(&workflow_id, &node_id) {
                            active.waiting = false;
                            match outcome.error {
                                Some(error) => {
                                    active.error = Some(error);
                                    active.loaded = false;
                                    active.raw_items.clear();
                                }
                                None => {
                                    active.error = None;
                                    active.loaded = true;
                                    active.raw_items = outcome.items;
                                    active.variables = outcome.variables;
                                }
                            }
                        }
                    }
                    refresh = true;
                }
                WfEvent::Action { outcome } => {
                    self.apply_chain_outcome(ctx, outcome);
                }
            }
        }
        if refresh && !self.in_settings {
            self.update_results(ctx);
        }
    }

    fn poll_pending_filter(&mut self, ctx: &Context) {
        let ready = self.pending_filter.as_ref().is_some_and(|pending| {
            !pending.spawned && pending.due.is_none_or(|due| Instant::now() >= due)
        });
        if ready {
            self.spawn_pending_filter(ctx);
        }
    }

    fn spawn_pending_filter(&mut self, ctx: &Context) {
        let Some(pending) = self.pending_filter.as_mut() else {
            return;
        };
        if pending.spawned {
            return;
        }
        pending.spawned = true;
        let request_id = pending.request_id;
        let workflow_id = pending.workflow_id.clone();
        let node_id = pending.node_id.clone();
        let query = pending.query.clone();
        let keyword = pending.keyword.clone();
        let variables = pending.variables.clone();
        let Some(workflow) = self.workflows.by_id(&workflow_id).cloned() else {
            self.current_request_id = 0;
            self.pending_filter = None;
            if let Some(active) = self.active_workflow.as_mut() {
                active.waiting = false;
                active.error = Some(format!("Workflow `{workflow_id}` is no longer installed"));
            }
            return;
        };
        let tx = self.wf_tx.clone();
        let worker_ctx = ctx.clone();
        let spawn_result = std::thread::Builder::new()
            .name("kestrel-workflow-filter".into())
            .spawn(move || {
                let _ = keyword;
                let outcome = engine::run_script_filter(&workflow, &node_id, &query, &variables);
                let _ = tx.send(WfEvent::Filter {
                    request_id,
                    workflow_id: workflow.id.clone(),
                    node_id,
                    outcome,
                });
                worker_ctx.request_repaint();
            });
        if let Err(error) = spawn_result {
            self.pending_filter = None;
            self.current_request_id = 0;
            if let Some(active) = self.active_workflow.as_mut() {
                active.waiting = false;
                active.error = Some(format!("Could not start the workflow worker: {error}"));
            }
        }
    }

    // -----------------------------------------------------------------------
    // Search orchestration
    // -----------------------------------------------------------------------

    fn update_results(&mut self, ctx: &Context) {
        let started = Instant::now();
        let query = self.query.clone();
        let workflow_match = self
            .workflows
            .match_trigger(&query)
            .map(|(workflow, trigger, rest)| (workflow.clone(), trigger.clone(), rest));
        if let Some((workflow, trigger, rest)) = workflow_match {
            self.results_for_workflow(ctx, &workflow, &trigger, &rest);
        } else {
            if self.pending_filter.is_some() {
                self.pending_filter = None;
                self.current_request_id = 0;
            }
            self.active_workflow = None;
            let result = core_search(
                &query,
                &self.config,
                &self.apps,
                &self.files,
                &self.usage,
                &self.clipboard,
                &self.config.snippets,
            );
            self.section = result.section;
            self.set_results(result.items);
        }
        self.last_search_ms = started.elapsed().as_secs_f32() * 1000.0;
    }

    fn set_results(&mut self, items: Vec<LauncherItem>) {
        self.results = items;
        if self.selected >= self.results.len() {
            self.selected = 0;
        }
    }

    fn results_for_workflow(
        &mut self,
        ctx: &Context,
        workflow: &Workflow,
        trigger: &crate::workflows::model::Trigger,
        rest: &str,
    ) {
        let keyword = trigger.keyword.clone();
        let section = format!("Workflow · {}", workflow.name);
        let Some(object) = workflow.object(&trigger.target).cloned() else {
            self.section = section;
            self.set_results(vec![workflow_error_item(
                &workflow.name,
                "The workflow trigger points to a missing object",
            )]);
            return;
        };
        let Object::ScriptFilter(filter) = object else {
            if self.pending_filter.is_some() {
                self.pending_filter = None;
                self.current_request_id = 0;
            }
            let args = if rest.is_empty() {
                Vec::new()
            } else {
                vec![rest.to_string()]
            };
            let title = if trigger.title.trim().is_empty() {
                workflow.name.clone()
            } else {
                trigger.title.clone()
            };
            let subtitle = if trigger.subtitle.trim().is_empty() {
                format!("Workflow · {} · press Enter to run", workflow.name)
            } else {
                format!("{} · Press Enter to run", trigger.subtitle)
            };
            let mut item = LauncherItem::new(
                format!("workflow:{}:{}:trigger", workflow.id, trigger.target),
                title,
                subtitle,
                ItemKind::Workflow,
                Action::WorkflowTrigger {
                    workflow_id: workflow.id.clone(),
                    target: trigger.target.clone(),
                    args,
                },
            )
            .with_badge(workflow.name.clone());
            item.score = 100.0;
            self.active_workflow = None;
            self.section = section;
            self.set_results(vec![item]);
            return;
        };

        if filter.argument == ArgumentMode::Required && rest.trim().is_empty() {
            let mut item = LauncherItem::new(
                format!("workflow:{}:{}:arguments", workflow.id, trigger.target),
                "Type an argument…",
                format!("Workflow · {}", workflow.name),
                ItemKind::Workflow,
                Action::Autocomplete(format!("{} ", keyword)),
            )
            .with_badge(workflow.name.clone());
            item.valid = false;
            self.active_workflow = None;
            if self.pending_filter.is_some() {
                self.pending_filter = None;
                self.current_request_id = 0;
            }
            self.section = section;
            self.set_results(vec![item]);
            return;
        }
        if filter.argument == ArgumentMode::NoArgument && !rest.is_empty() {
            let mut item = LauncherItem::new(
                format!("workflow:{}:{}:noarguments", workflow.id, trigger.target),
                "This workflow takes no arguments",
                "Clear the text after the keyword",
                ItemKind::Info,
                Action::None,
            )
            .with_badge(workflow.name.clone());
            item.valid = false;
            self.active_workflow = None;
            if self.pending_filter.is_some() {
                self.pending_filter = None;
                self.current_request_id = 0;
            }
            self.section = section;
            self.set_results(vec![item]);
            return;
        }

        let same_active = self
            .active_workflow
            .as_ref()
            .is_some_and(|active| active.matches(&workflow.id, &trigger.target));
        if !same_active {
            self.active_workflow =
                Some(ActiveWorkflow::new(&workflow.id, &trigger.target, &keyword));
        }

        let mut schedule_query: Option<String> = None;
        let mut schedule_variables: BTreeMap<String, String> = BTreeMap::new();
        if let Some(active) = self.active_workflow.as_mut() {
            active.keyword = keyword.clone();
            active.typed = rest.to_string();
            if filter.filter_results {
                if active.waiting {
                    // The script runs once, then every keystroke filters locally.
                } else if active.error.is_some() {
                    if active.attempted_query != rest {
                        active.waiting = true;
                        active.loaded = false;
                        active.error = None;
                        active.raw_items.clear();
                        active.attempted_query = rest.to_string();
                        schedule_query = Some(rest.to_string());
                    }
                } else if !active.loaded {
                    active.waiting = true;
                    active.error = None;
                    active.attempted_query = rest.to_string();
                    schedule_query = Some(rest.to_string());
                }
            } else if active.waiting {
                if active.attempted_query != rest {
                    active.attempted_query = rest.to_string();
                    schedule_query = Some(rest.to_string());
                }
            } else if active.error.is_some() {
                if active.attempted_query != rest {
                    active.waiting = true;
                    active.error = None;
                    active.attempted_query = rest.to_string();
                    schedule_query = Some(rest.to_string());
                }
            } else if !active.loaded || active.attempted_query != rest {
                active.waiting = true;
                active.error = None;
                active.attempted_query = rest.to_string();
                schedule_query = Some(rest.to_string());
            }
            if schedule_query.is_some() {
                schedule_variables = active.variables.clone();
            }
        }
        if let Some(schedule_query) = schedule_query {
            self.schedule_filter(
                ctx,
                workflow,
                &trigger.target,
                &keyword,
                schedule_query,
                filter.queue_delay_ms,
                schedule_variables,
            );
        }

        let items = self.render_active_workflow(workflow, trigger, &filter, rest);
        self.section = section;
        self.set_results(items);
    }

    #[allow(clippy::too_many_arguments)]
    fn schedule_filter(
        &mut self,
        ctx: &Context,
        workflow: &Workflow,
        node_id: &str,
        keyword: &str,
        query: String,
        delay_ms: u64,
        variables: BTreeMap<String, String>,
    ) {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        let request_id = self.next_request_id;
        self.current_request_id = request_id;
        let delay = delay_ms.min(2_000);
        self.pending_filter = Some(PendingFilter {
            request_id,
            workflow_id: workflow.id.clone(),
            node_id: node_id.to_string(),
            keyword: keyword.to_string(),
            query,
            due: (delay > 0).then(|| Instant::now() + Duration::from_millis(delay)),
            spawned: false,
            variables,
        });
        if delay == 0 {
            self.spawn_pending_filter(ctx);
        } else {
            ctx.request_repaint_after(Duration::from_millis(delay));
        }
    }

    fn render_active_workflow(
        &self,
        workflow: &Workflow,
        trigger: &crate::workflows::model::Trigger,
        filter: &ScriptFilter,
        rest: &str,
    ) -> Vec<LauncherItem> {
        let Some(active) = self.active_workflow.as_ref() else {
            return vec![search::workflow_placeholder(
                workflow,
                &trigger.target,
                rest,
                false,
            )];
        };
        if let Some(error) = &active.error {
            return vec![workflow_error_item(&workflow.name, error)];
        }
        let mut items = Vec::new();
        if !active.loaded {
            return vec![search::workflow_placeholder(
                workflow,
                &trigger.target,
                rest,
                active.waiting,
            )];
        }
        if filter.filter_results {
            let matches = search::filter_workflow_items(&active.raw_items, rest);
            for (score, result) in matches.into_iter().take(self.config.max_results) {
                items.push(search::workflow_result_item(
                    workflow,
                    &trigger.target,
                    result,
                    &active.variables,
                    score,
                ));
            }
            if items.is_empty() {
                let mut item = LauncherItem::new(
                    format!("workflow:{}:{}:nomatch", workflow.id, trigger.target),
                    "No matching results",
                    format!("Workflow · {}", workflow.name),
                    ItemKind::Info,
                    Action::None,
                )
                .with_badge(workflow.name.clone());
                item.valid = false;
                items.push(item);
            }
        } else {
            for (index, result) in active
                .raw_items
                .iter()
                .take(self.config.max_results)
                .enumerate()
            {
                items.push(search::workflow_result_item(
                    workflow,
                    &trigger.target,
                    result,
                    &active.variables,
                    10_000.0 - index as f32,
                ));
            }
            if items.is_empty() {
                let mut item = LauncherItem::new(
                    format!("workflow:{}:{}:empty", workflow.id, trigger.target),
                    "No results",
                    format!("Workflow · {} returned no items", workflow.name),
                    ItemKind::Info,
                    Action::None,
                )
                .with_badge(workflow.name.clone());
                item.valid = false;
                items.push(item);
            }
        }
        items
    }

    fn append_workflow_log(&mut self, line: String) {
        self.workflow_logs.push(line);
        if self.workflow_logs.len() > MAX_WORKFLOW_LOGS {
            let excess = self.workflow_logs.len() - MAX_WORKFLOW_LOGS;
            self.workflow_logs.drain(0..excess);
        }
    }

    fn append_workflow_logs(&mut self, label: &str, logs: &[String]) {
        for line in logs {
            self.append_workflow_log(format!("[{label}] {line}"));
        }
    }

    // -----------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------

    fn apply_chain_outcome(&mut self, ctx: &Context, outcome: ChainOutcome) {
        self.pending_action = None;
        let mut errors = outcome.errors.clone();
        self.append_workflow_logs("action", &outcome.logs);
        for error in &errors {
            self.append_workflow_log(format!("[action] error: {error}"));
        }
        let mut did_terminal = false;
        let mut did_notify = false;
        for effect in outcome.effects {
            match effect {
                Effect::OpenUrl(url) => match open::open_url(&url) {
                    Ok(()) => did_terminal = true,
                    Err(error) => errors.push(error),
                },
                Effect::OpenPath(path) => match open::open_path(&expand_tilde(&path)) {
                    Ok(()) => did_terminal = true,
                    Err(error) => errors.push(error),
                },
                Effect::Copy(text) => match self.copy_to_clipboard(&text) {
                    Ok(()) => did_terminal = true,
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
            self.append_workflow_log(format!("[action] failed: {message}"));
            self.show_toast(ToastKind::Error, message);
            return;
        }
        if did_terminal {
            self.hide_window(ctx);
        } else if did_notify {
            self.auto_hide_at = Some(Instant::now() + Duration::from_millis(1_900));
            ctx.request_repaint_after(Duration::from_millis(1_900));
        } else {
            self.show_toast(
                ToastKind::Warning,
                "The workflow finished without producing an action",
            );
        }
    }

    fn start_workflow_action(
        &mut self,
        ctx: &Context,
        workflow_id: &str,
        start: &str,
        args: Vec<String>,
        variables: BTreeMap<String, String>,
    ) {
        if self.pending_action.is_some() {
            return;
        }
        let Some(workflow) = self.workflows.by_id(workflow_id).cloned() else {
            self.show_toast(ToastKind::Error, "The workflow is no longer installed");
            return;
        };
        self.pending_action = Some("Running workflow action…".to_string());
        let tx = self.wf_tx.clone();
        let worker_ctx = ctx.clone();
        let start = start.to_string();
        let spawn_result = std::thread::Builder::new()
            .name("kestrel-workflow-action".into())
            .spawn(move || {
                let outcome = engine::run_action_chain(&workflow, &start, &args, &variables);
                let _ = tx.send(WfEvent::Action { outcome });
                worker_ctx.request_repaint();
            });
        if let Err(error) = spawn_result {
            self.pending_action = None;
            self.show_toast(
                ToastKind::Error,
                format!("Could not start the workflow worker: {error}"),
            );
        }
        ctx.request_repaint();
    }

    fn copy_to_clipboard(&mut self, text: &str) -> Result<(), String> {
        if self.clipboard_handle.is_none() {
            self.clipboard_handle = arboard::Clipboard::new().ok();
        }
        let Some(handle) = self.clipboard_handle.as_mut() else {
            return Err("Clipboard is unavailable on this desktop session".into());
        };
        handle
            .set_text(text.to_string())
            .map_err(|error| format!("Could not write to clipboard: {error}"))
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
            Action::WorkflowResult(selection) => {
                if !item.valid || !selection.valid {
                    if let Some(autocomplete) = selection.autocomplete.as_ref() {
                        let keyword = self
                            .active_workflow
                            .as_ref()
                            .map(|active| active.keyword.clone())
                            .unwrap_or_default();
                        let query = if keyword.is_empty() {
                            autocomplete.clone()
                        } else {
                            format!("{keyword} {autocomplete}")
                        };
                        self.set_query(ctx, &query);
                    }
                    return;
                }
                let Some(next) = selection.next.clone() else {
                    self.show_toast(
                        ToastKind::Error,
                        format!("No action is connected to this {} item", "workflow"),
                    );
                    return;
                };
                self.record_usage(&item.id);
                self.start_workflow_action(
                    ctx,
                    &selection.workflow_id,
                    &next,
                    selection.args,
                    selection.variables,
                );
            }
            Action::WorkflowTrigger {
                workflow_id,
                target,
                args,
            } => {
                self.record_usage(&item.id);
                self.start_workflow_action(ctx, &workflow_id, &target, args, BTreeMap::new());
            }
            Action::Settings(tab) => {
                self.open_settings(ctx, tab.unwrap_or(SettingsTab::General));
            }
            Action::CopyText(text) => match self.copy_to_clipboard(&text) {
                Ok(()) => {
                    self.record_usage(&item.id);
                    self.hide_window(ctx);
                }
                Err(error) => self.show_toast(ToastKind::Error, error),
            },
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
                let shell = open::default_shell();
                let args = open::shell_args(&command);
                if let Err(error) = open::launch(&shell, &args, None) {
                    self.show_toast(ToastKind::Error, error);
                    return;
                }
                self.record_usage(&item.id);
                self.hide_window(ctx);
            }
            Action::ClearClipboard => {
                self.clipboard.clear();
                let _ = self.clipboard.save();
                self.show_toast(ToastKind::Success, "Clipboard history cleared");
                self.update_results(ctx);
            }
            Action::ReindexFiles => {
                self.files = FileIndex::default();
                self.start_file_index(ctx, false);
                self.show_toast(ToastKind::Info, "Rebuilding the file index…");
                self.update_results(ctx);
            }
            Action::ReloadWorkflows => {
                self.reload_all(ctx);
                self.show_toast(
                    ToastKind::Success,
                    "Reloaded configuration, apps and workflows",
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
            Action::WorkflowResult(selection) => {
                if let Some(autocomplete) = selection.autocomplete {
                    let keyword = self
                        .active_workflow
                        .as_ref()
                        .map(|active| active.keyword.clone())
                        .unwrap_or_default();
                    let query = if keyword.is_empty() {
                        autocomplete
                    } else {
                        format!("{keyword} {autocomplete}")
                    };
                    self.set_query(ctx, &query);
                }
            }
            _ => {}
        }
    }

    fn set_query(&mut self, ctx: &Context, query: &str) {
        self.query = query.to_string();
        self.selected = 0;
        self.scroll_to_selected = false;
        self.input_focus_pending = true;
        self.update_results(ctx);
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
        if self.config.hotkey != old_hotkey {
            if let Err(error) = self.hotkey.register(&self.config.hotkey) {
                self.global_notice = Some(error.clone());
                self.show_toast(ToastKind::Warning, error);
            }
        }
        self.apps = apps::scan_applications();
        self.workflows.reload();
        self.icon_cache.clear();
        self.icon_failed.clear();
        self.active_workflow = None;
        self.pending_filter = None;
        self.current_request_id = 0;
        self.confirm_remove = None;
        if !self.in_settings {
            self.update_results(ctx);
        }
    }

    fn import_workflow(&mut self) {
        let input = self.workflow_import_path.trim();
        if input.is_empty() {
            self.settings_message = Some(SettingsMessage {
                text: "Enter the path of an .alfredworkflow file to import".into(),
                error: true,
            });
            return;
        }
        let path = expand_tilde(input);
        let result = importer::import_alfred_workflow(&path, &paths::workflows_dir());
        match result {
            Ok(report) => {
                self.after_import(report);
                self.workflow_import_path.clear();
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
    }

    fn after_import(&mut self, report: ImportReport) {
        self.workflows.reload();
        if report.disabled {
            let _ = self.workflows.set_enabled(&report.workflow.id, false);
        }
        self.icon_cache.clear();
        self.icon_failed.clear();
        self.active_workflow = None;
        self.pending_filter = None;
        self.current_request_id = 0;
        self.confirm_remove = None;
        let mut message = format!(
            "Imported “{}” · {} trigger{} · {} file{}",
            report.workflow.name,
            report.workflow.triggers.len(),
            if report.workflow.triggers.len() == 1 {
                ""
            } else {
                "s"
            },
            report.files,
            if report.files == 1 { "" } else { "s" }
        );
        if !report.unsupported.is_empty() {
            message.push_str(&format!(". Skipped: {}", report.unsupported.join(", ")));
        }
        self.settings_message = Some(SettingsMessage {
            text: message,
            error: false,
        });
    }

    fn show_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast = Some(Toast {
            kind,
            text: text.into(),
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
    }

    // -----------------------------------------------------------------------
    // Window and keyboard handling
    // -----------------------------------------------------------------------

    fn hide_window(&mut self, ctx: &Context) {
        if self.pending_action.is_some() {
            return;
        }
        if self.config_dirty {
            let _ = self.save_config_now();
        }
        // Keep the process in the taskbar/dock: iconify the native window
        // instead of hiding it, so its taskbar button remains available.
        // The launcher content is cleared and not repainted while minimized.
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        self.hidden = true;
        self.hidden_focus_lost = ctx.input(|input| input.viewport().focused) != Some(true);
        self.query.clear();
        self.results.clear();
        self.selected = 0;
        self.section.clear();
        self.active_workflow = None;
        self.pending_filter = None;
        self.current_request_id = 0;
        self.auto_hide_at = None;
        self.input_focus_pending = false;
    }

    fn show_window(&mut self, ctx: &Context) {
        self.hidden = false;
        self.hidden_focus_lost = false;
        self.in_settings = false;
        self.compact_window = true;
        self.query.clear();
        self.selected = 0;
        self.active_workflow = None;
        self.pending_filter = None;
        self.current_request_id = 0;
        self.auto_hide_at = None;
        self.last_show_at = Instant::now();
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
            egui::viewport::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(COMPACT_SIZE));
        self.position_window(ctx, false);
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.input_focus_pending = true;
        self.update_results(ctx);
        ctx.request_repaint();
    }

    fn sync_launcher_size(&mut self, ctx: &Context) {
        if self.in_settings {
            return;
        }
        let compact = self.query.trim().is_empty();
        if compact == self.compact_window {
            return;
        }
        self.compact_window = compact;
        let size = if compact { COMPACT_SIZE } else { LAUNCHER_SIZE };
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        self.position_window(ctx, false);
        ctx.request_repaint();
    }

    /// Bring an already-visible launcher to the front without resetting the
    /// current query, section or settings page.
    fn raise_window(&mut self, ctx: &Context) {
        self.hidden = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(
            egui::viewport::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.input_focus_pending = true;
        self.last_show_at = Instant::now();
        self.auto_hide_at = None;
        ctx.request_repaint();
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

    fn position_window(&mut self, ctx: &Context, settings: bool) {
        let size = if settings {
            SETTINGS_SIZE
        } else if self.compact_window {
            COMPACT_SIZE
        } else {
            LAUNCHER_SIZE
        };
        if let Some(monitor) = ctx.input(|input| input.viewport().monitor_size) {
            let x = ((monitor.x - size.x) * 0.5).max(0.0);
            let y = if settings {
                ((monitor.y - size.y) * 0.5).max(0.0)
            } else {
                (monitor.y * 0.16).max(0.0)
            };
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(x, y)));
            self.positioned = true;
        }
    }

    fn open_settings(&mut self, ctx: &Context, tab: SettingsTab) {
        self.in_settings = true;
        self.compact_window = false;
        self.settings_tab = tab;
        self.settings_message = None;
        self.confirm_remove = None;
        self.settings_hotkey = self.config.hotkey.clone();
        self.settings_roots = self.config.file_roots.join("\n");
        self.workflow_import_path.clear();
        self.query.clear();
        self.active_workflow = None;
        self.pending_filter = None;
        self.current_request_id = 0;
        self.input_focus_pending = false;
        self.auto_hide_at = None;
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(SETTINGS_SIZE));
        self.position_window(ctx, true);
        ctx.request_repaint();
    }

    fn close_settings(&mut self, ctx: &Context) {
        if self.config_dirty && !self.save_config_now() {
            return;
        }
        self.in_settings = false;
        self.compact_window = true;
        self.query.clear();
        self.selected = 0;
        self.settings_message = None;
        self.confirm_remove = None;
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(COMPACT_SIZE));
        self.position_window(ctx, false);
        self.last_show_at = Instant::now();
        self.input_focus_pending = true;
        self.update_results(ctx);
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn save_and_apply_hotkey(&mut self, ctx: &Context) {
        let spec = self.settings_hotkey.trim().to_string();
        let portal = self.hotkey.is_portal();
        match self.hotkey.register(&spec) {
            Ok(()) => {
                self.global_notice = None;
                let text = if portal {
                    self.pending_portal_hotkey = Some(spec.clone());
                    self.settings_hotkey = spec.clone();
                    format!(
                        "Requesting {} from the desktop's GlobalShortcuts portal — confirm it in \
                         the system dialog",
                        hotkey::display_hotkey(&spec)
                    )
                } else {
                    self.config.hotkey = spec.clone();
                    self.settings_hotkey = spec.clone();
                    format!("Global hotkey set to {}", hotkey::display_hotkey(&spec))
                };
                self.settings_message = Some(SettingsMessage { text, error: false });
                if !portal {
                    self.save_config_now();
                }
                ctx.request_repaint();
            }
            Err(error) => {
                self.settings_message = Some(SettingsMessage {
                    text: error,
                    error: true,
                });
            }
        }
    }

    fn handle_launcher_keys(&mut self, ctx: &Context) {
        if self.pending_action.is_some() {
            let quit =
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q));
            if quit {
                self.save_all();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        let actions = ctx.input_mut(|input| {
            // Evaluate in this exact order: more specific shortcuts must consume
            // their key event before the plain-key checks.
            let quit = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Q);
            let settings = input.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma);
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
        if self.query.trim().is_empty() {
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
            self.tab_complete(ctx);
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
                                RichText::new("Search apps, files and workflows…")
                                    .color(theme.faint),
                            )
                            .desired_width(f32::INFINITY)
                            .vertical_align(Align::Center),
                    );
                    let query_changed = self.query != before;
                    if self.input_focus_pending {
                        response.request_focus();
                        self.input_focus_pending = false;
                    }
                    if query_changed {
                        self.selected = 0;
                        self.scroll_to_selected = false;
                        self.auto_hide_at = None;
                        self.update_results(ctx);
                        self.sync_launcher_size(ctx);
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
                        let response = response.on_hover_text("Open settings (Ctrl+,)");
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
                    if self.query.trim().is_empty() {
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
                        let section = if self.section.is_empty() { "Search" } else { self.section.as_str() };
                        painter.text(
                            Pos2::new(header_rect.left() + 2.0, header_rect.center().y),
                            Align2::LEFT_CENTER,
                            section.to_uppercase(),
                            theme::bold(10.5),
                            theme.faint,
                        );
                        let count_label = match self.results.len() {
                            0 => "No results".to_string(),
                            1 => "1 result".to_string(),
                            count => format!("{count} results"),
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
                    let mouse_active = ctx.input(|input| input.pointer.delta() != Vec2::ZERO);
                    let mut hovered_index: Option<usize> = None;
                    let selected_index = self.selected;
                    let scroll_to_selected = self.scroll_to_selected;
                    let results_snapshot: Vec<LauncherItem> = self.results.clone();
                    ScrollArea::vertical()
                        .id_salt("kestrel_results")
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
                                    "No matches",
                                    theme::bold(17.0),
                                    theme.text,
                                );
                                painter.text(
                                    center + Vec2::new(0.0, 36.0),
                                    Align2::CENTER_CENTER,
                                    "Try another spelling, or enable web fallbacks in Settings",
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
                    if let Some(index) = hovered_index {
                        self.selected = index;
                    }
                    self.scroll_to_selected = false;

                    // Footer row.
                    let (footer_rect, _) = ui.allocate_exact_size(Vec2::new(width, footer_h), Sense::hover());
                    {
                        let painter = ui.painter().clone();
                        let hints = if cfg!(target_os = "macos") {
                            "↑↓  ·  Enter Open  ·  Option+Enter Reveal  ·  Cmd+Enter Copy  ·  Tab Complete  ·  Esc Hide"
                        } else {
                            "↑↓  ·  Enter Open  ·  Alt+Enter Reveal  ·  Ctrl+Enter Copy  ·  Tab Complete  ·  Esc Hide"
                        };
                        painter.text(
                            Pos2::new(footer_rect.left() + 2.0, footer_rect.center().y),
                            Align2::LEFT_CENTER,
                            hints,
                            egui::FontId::proportional(11.0),
                            theme.faint,
                        );
                        let (status, spinning) = self.footer_status();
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
                                egui::FontId::proportional(11.0),
                                theme.faint,
                            );
                        } else {
                            painter.text(
                                Pos2::new(footer_rect.right() - 2.0, footer_rect.center().y),
                                Align2::RIGHT_CENTER,
                                status,
                                egui::FontId::proportional(11.0),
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
        if self.pending_action.is_some()
            || self.pending_filter.is_some()
            || self
                .active_workflow
                .as_ref()
                .is_some_and(|active| active.waiting)
        {
            return ("Workflow running".into(), true);
        }
        if !self.config.file_index_enabled {
            return ("File index off".into(), false);
        }
        if self.file_indexing {
            let count = self.file_progress.max(self.files.entries.len());
            return (format!("Indexing files · {}", format_count(count)), true);
        }
        if self.files.ready {
            let count = self.files.entries.len();
            let suffix = if self.files.truncated {
                " · limit reached"
            } else {
                ""
            };
            return (
                format!("{} files indexed{}", format_count(count), suffix),
                false,
            );
        }
        ("File index not built".into(), false)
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
                            "Settings",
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
                            RichText::new("Done")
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
                                            RichText::new("Local-first · no telemetry")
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
                                                            SettingsTab::Appearance => self
                                                                .settings_appearance(
                                                                    ui, ctx, theme,
                                                                ),
                                                            SettingsTab::Files => {
                                                                self.settings_files(ui, ctx, theme)
                                                            }
                                                            SettingsTab::Clipboard => self
                                                                .settings_clipboard(ui, ctx, theme),
                                                            SettingsTab::Workflows => self
                                                                .settings_workflows(ui, ctx, theme),
                                                            SettingsTab::About => {
                                                                self.settings_about(ui, ctx, theme)
                                                            }
                                                        }
                                                        ui.add_space(14.0);
                                                        ui.label(
                                                            RichText::new(
                                                                "Changes are saved automatically.",
                                                            )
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
                if portal_backend {
                    "Wayland: the shortcut is registered through the desktop's GlobalShortcuts portal. \
                     The desktop may show a confirmation dialog and can let you choose the final \
                     key combination; a desktop-provided activation token restores the minimized \
                     window. Without the portal, bind a system shortcut to `kestrel --show` \
                     (restoring a minimized window then depends on the compositor)."
                } else {
                    "Summon Kestrel from any application. Works on Windows, macOS and X11 desktops."
                },
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add_sized(
                    [240.0, CONTROL_HEIGHT],
                    TextEdit::singleline(&mut self.settings_hotkey)
                        .id(Id::new("settings_hotkey"))
                        .font(egui::FontId::monospace(13.0))
                        .margin(Margin::symmetric(10, 4))
                        .vertical_align(Align::Center)
                        .hint_text("Ctrl+Space"),
                );
                if ui
                    .add(
                        Button::new(RichText::new("Apply").color(theme.on_accent))
                            .fill(theme.accent)
                            .stroke(Stroke::new(1.0_f32, theme.accent_border))
                            .min_size(Vec2::new(84.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    apply_hotkey = true;
                }
                if ui
                    .add(Button::new("Reset to default").min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    self.settings_hotkey = Config::default().hotkey;
                }
            });
            ui.add_space(6.0);
            settings_hint(
                ui,
                theme,
                &format!(
                    "Example syntax: Ctrl+Space · Alt+Space · Super+K · Ctrl+Shift+P (currently {})",
                    hotkey::display_hotkey(&self.config.hotkey)
                ),
            );
        });
        if apply_hotkey {
            self.save_and_apply_hotkey(ctx);
        }

        let mut changed = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Window");
            changed |= settings_toggle_row(
                ui,
                theme,
                "Hide when switching apps",
                "Automatically hide the launcher when another application gets focus.",
                &mut self.config.hide_on_blur,
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Search results");
            changed |= settings_toggle_row(
                ui,
                theme,
                "Web fallbacks",
                "Offer web searches when nothing local matches.",
                &mut self.config.show_web_fallbacks,
            );
            changed |= settings_toggle_row(
                ui,
                theme,
                "Usage ranking",
                "Learn from usage and rank frequently used results higher.",
                &mut self.config.usage_ranking,
            );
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
        let workflow_count = self.workflows.workflows.len();
        let trigger_count = self.workflows.trigger_count();
        let files_ready = self.files.ready;
        let files_count = self.files.entries.len();
        let files_indexing = self.file_indexing;
        let config_path = paths::config_file().display().to_string();
        let data_path = paths::data_dir().display().to_string();
        let mut refresh_apps = false;
        let mut reload_workflows = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Status");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                settings_stat(ui, theme, "Applications", &format_count(apps_count));
                settings_stat(ui, theme, "Workflows", &format_count(workflow_count));
                settings_stat(ui, theme, "Triggers", &format_count(trigger_count));
                settings_stat(ui, theme, "Files indexed", &format_count(files_count));
            });
            ui.add_space(8.0);
            let file_status = if !self.config.file_index_enabled {
                "File index disabled".to_string()
            } else if files_indexing {
                "File index is rebuilding in the background".to_string()
            } else if files_ready {
                format!("File index ready · {} entries", format_count(files_count))
            } else {
                "File index has not been built yet".to_string()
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
                        Button::new("Refresh applications")
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    refresh_apps = true;
                }
                if ui
                    .add(Button::new("Reload workflows").min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    reload_workflows = true;
                }
            });
        });
        if refresh_apps {
            self.apps = apps::scan_applications();
            self.settings_message = Some(SettingsMessage {
                text: format!("Refreshed applications · {} installed", self.apps.len()),
                error: false,
            });
        }
        if reload_workflows {
            self.workflows.reload();
            self.icon_cache.clear();
            self.icon_failed.clear();
            self.settings_message = Some(SettingsMessage {
                text: format!("Reloaded {} workflows", self.workflows.workflows.len()),
                error: false,
            });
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
                "Fast, local and keyboard-first",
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
                    Button::new(RichText::new("Apply & reindex").color(theme.on_accent))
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
            self.files = FileIndex::default();
            self.start_file_index(ctx, false);
            self.settings_message = Some(SettingsMessage {
                text: "File index rebuild started in the background".into(),
                error: false,
            });
        }

        let status = if !self.config.file_index_enabled {
            "The file index is disabled. Enable it and apply to rebuild.".to_string()
        } else if self.file_indexing {
            format!(
                "Indexing… {} entries discovered so far",
                format_count(self.file_progress.max(self.files.entries.len()))
            )
        } else if let Some(error) = &self.file_error {
            format!("Indexer error: {error}")
        } else if self.files.ready {
            format!(
                "{} entries indexed{}",
                format_count(self.files.entries.len()),
                if self.files.truncated {
                    " (entry limit reached)"
                } else {
                    ""
                }
            )
        } else {
            "No index yet".to_string()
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
                    Button::new("Rebuild now").min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                )
                .clicked()
            {
                reindex = true;
            }
        });
        if reindex {
            self.save_config_now();
            self.files = FileIndex::default();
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
            settings_hint(
                ui,
                theme,
                "Clipboard recording is opt-in and off by default. Data stays on this device in clipboard.json; no images or binaries are stored.",
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} clips stored · enter `{}` in the launcher to browse",
                        self.clipboard.items.len(),
                        self.config.clipboard_keyword
                    ))
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            Button::new("Clear clipboard history")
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
            let count = self.config.snippets.len();
            for index in 0..count {
                Frame::NONE
                    .fill(theme.surface_alt)
                    .stroke(Stroke::new(1.0_f32, theme.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(10))
                    .outer_margin(Margin::symmetric(0, 4))
                    .show(ui, |ui| {
                        let snippet = &mut self.config.snippets[index];
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            ui.add_sized(
                                [180.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut snippet.name)
                                    .id(Id::new(("snippet_name", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text("Name"),
                            );
                            ui.add_sized(
                                [130.0, CONTROL_HEIGHT],
                                TextEdit::singleline(&mut snippet.keyword)
                                    .id(Id::new(("snippet_keyword", index)))
                                    .margin(Margin::symmetric(10, 4))
                                    .vertical_align(Align::Center)
                                    .hint_text("Keyword"),
                            );
                            if ui
                                .add(Button::new("Remove").min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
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
                                    .hint_text("Content to copy"),
                            )
                            .changed();
                    });
            }
            if ui
                .add(Button::new("Add snippet").min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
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
                name: "New snippet".into(),
                keyword: String::new(),
                content: String::new(),
            });
            snippets_changed = true;
        }
        if snippets_changed {
            self.mark_config_dirty();
        }
    }

    fn settings_workflows(&mut self, ui: &mut Ui, _ctx: &Context, theme: &Theme) {
        let mut import_clicked = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Import a workflow");
            settings_hint(
                ui,
                theme,
                "Paste the path of an .alfredworkflow file. Keyword triggers, Script Filters, shell actions, Open URL, clipboard and notification objects are translated; AppleScript, GUI objects and hotkeys are reported as unsupported.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add_sized(
                    [400.0, CONTROL_HEIGHT],
                    TextEdit::singleline(&mut self.workflow_import_path)
                        .id(Id::new("workflow_import_path"))
                        .margin(Margin::symmetric(10, 4))
                        .vertical_align(Align::Center)
                        .hint_text("/path/to/MyWorkflow.alfredworkflow"),
                );
                if ui
                    .add(
                        Button::new(RichText::new("Import").color(theme.on_accent))
                            .fill(theme.accent)
                            .stroke(Stroke::new(1.0_f32, theme.accent_border))
                            .min_size(Vec2::new(84.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    import_clicked = true;
                }
            });
            settings_hint(
                ui,
                theme,
                &format!(
                    "Installed plugins live in {}",
                    paths::workflows_dir().display()
                ),
            );
        });
        if import_clicked {
            self.import_workflow();
        }

        if !self.workflows.errors.is_empty() {
            let errors = self.workflows.errors.clone();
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
                    settings_hint(ui, theme, &format!("…and {} more", errors.len() - 6));
                }
            });
        }

        let snapshot = self.workflows.workflows.clone();
        let confirm_id = self.confirm_remove.clone();
        let mut toggle: Option<(String, bool)> = None;
        let mut reveal: Option<PathBuf> = None;
        let mut remove: Option<String> = None;
        let mut next_confirm: Option<String> = confirm_id.clone();
        if snapshot.is_empty() {
            settings_card(ui, theme, |ui| {
                settings_heading(ui, theme, "No workflows installed yet");
                settings_hint(
                    ui,
                    theme,
                    "Import an .alfredworkflow package above. A native workflow is a folder containing workflow.json; see examples/workflows in the source repository.",
                );
            });
        }
        for workflow in &snapshot {
            let enabled = self.workflows.is_enabled(&workflow.id);
            let mut enabled_local = enabled;
            let confirming = confirm_id.as_deref() == Some(workflow.id.as_str());
            let workflow_id = workflow.id.clone();
            let workflow_dir = workflow.dir.clone();
            let trigger_lines: Vec<String> = workflow
                .triggers
                .iter()
                .map(|trigger| {
                    format!(
                        "{}  →  {}{}",
                        trigger.keyword,
                        trigger.target,
                        if trigger.with_space {
                            "  (space allowed)"
                        } else {
                            ""
                        }
                    )
                })
                .collect();
            let source = workflow.source.clone();
            let warnings = workflow.warnings.clone();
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
                            RichText::new(&workflow.name)
                                .font(theme::bold(15.0))
                                .color(theme.text),
                        );
                        ui.label(
                            RichText::new(format!("v{}", workflow.version))
                                .font(egui::FontId::proportional(11.0))
                                .color(theme.faint),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.checkbox(&mut enabled_local, "Enabled").changed() {
                                toggle = Some((workflow_id.clone(), enabled_local));
                            }
                        });
                    });
                    settings_hint(
                        ui,
                        theme,
                        &format!("id: {}  ·  {}", workflow.id, workflow.dir.display()),
                    );
                    if let Some(source) = &source {
                        settings_hint(ui, theme, source);
                    }
                    if !workflow.description.trim().is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(&workflow.description)
                                .font(egui::FontId::proportional(12.5))
                                .color(theme.muted),
                        );
                    }
                    if !trigger_lines.is_empty() {
                        ui.add_space(6.0);
                        for line in &trigger_lines {
                            ui.label(
                                RichText::new(line)
                                    .font(egui::FontId::monospace(11.5))
                                    .color(theme.text),
                            );
                        }
                    }
                    if !warnings.is_empty() {
                        ui.add_space(4.0);
                        for warning in warnings.iter().take(4) {
                            ui.label(
                                RichText::new(format!("note: {}", truncate_chars(warning, 160)))
                                    .font(egui::FontId::proportional(11.0))
                                    .color(theme.warning),
                            );
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if ui.small_button("Open folder").clicked() {
                            reveal = Some(workflow_dir.clone());
                        }
                        if confirming {
                            if ui
                                .add(
                                    Button::new("Confirm removal")
                                        .fill(Color32::from_rgba_unmultiplied(0xD9, 0x4A, 0x4A, 30))
                                        .stroke(Stroke::new(1.0_f32, theme.danger)),
                                )
                                .clicked()
                            {
                                remove = Some(workflow_id.clone());
                                next_confirm = None;
                            }
                            if ui.small_button("Cancel").clicked() {
                                next_confirm = None;
                            }
                        } else if ui.small_button("Remove").clicked() {
                            next_confirm = Some(workflow_id.clone());
                        }
                    });
                });
        }
        self.confirm_remove = next_confirm;
        if let Some((id, enabled)) = toggle {
            let _ = self.workflows.set_enabled(&id, enabled);
            self.active_workflow = None;
            self.pending_filter = None;
            self.current_request_id = 0;
            self.settings_message = Some(SettingsMessage {
                text: format!(
                    "Workflow {id} {}",
                    if enabled { "enabled" } else { "disabled" }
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
            match self.workflows.remove(&id) {
                Ok(()) => {
                    self.active_workflow = None;
                    self.pending_filter = None;
                    self.current_request_id = 0;
                    self.icon_cache.clear();
                    self.icon_failed.clear();
                    self.settings_message = Some(SettingsMessage {
                        text: format!("Removed workflow {id}"),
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

        let logs = self.workflow_logs.clone();
        let mut clear_logs = false;
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Debug log");
            settings_hint(
                ui,
                theme,
                "Recent Script Filter and action output. Long stderr/stdout is truncated. KESTREL_DEBUG=1 sets alfred_debug=1 for scripts.",
            );
            ui.add_space(4.0);
            if logs.is_empty() {
                settings_hint(ui, theme, "No workflow activity yet.");
            } else {
                ScrollArea::vertical()
                    .id_salt("workflow_logs")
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
                    .add(Button::new("Clear log").min_size(Vec2::new(0.0, CONTROL_HEIGHT)))
                    .clicked()
                {
                    clear_logs = true;
                }
                if ui
                    .add(
                        Button::new("Open workflow folder")
                            .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    if let Err(error) = open::open_path(&paths::workflows_dir()) {
                        self.settings_message = Some(SettingsMessage {
                            text: error,
                            error: true,
                        });
                    }
                }
            });
        });
        if clear_logs {
            self.workflow_logs.clear();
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
                RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("A fast, local-first launcher for Linux, Windows and macOS. Search applications and files, calculate inline, keep clipboard history, and extend everything with workflows.")
                    .font(egui::FontId::proportional(13.0))
                    .color(theme.text),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new("Built with Rust, egui/eframe (OpenGL), global-hotkey, arboard, and a small native workflow engine. No telemetry, no account, no network calls except the web searches you explicitly trigger.")
                    .font(egui::FontId::proportional(12.0))
                    .color(theme.muted),
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Shortcuts");
            let rows = if cfg!(target_os = "macos") {
                [
                    ("⌥Space", "Toggle the launcher (show, raise, or hide)"),
                    ("↵", "Open the selected result"),
                    ("⌥↵", "Reveal the selected file"),
                    ("⌘↵ / ⌘C", "Copy the selected result"),
                    ("Tab", "Complete a workflow result"),
                    ("⌘,", "Open settings"),
                    ("Esc", "Minimize the launcher and keep its Dock icon"),
                ]
            } else {
                [
                    (
                        "Alt+Space",
                        "Toggle the launcher (show, raise, or hide; configurable)",
                    ),
                    ("Enter", "Open the selected result"),
                    ("Alt+Enter", "Reveal the selected file"),
                    ("Ctrl+Enter / Ctrl+C", "Copy the selected result"),
                    ("Tab", "Complete a workflow result"),
                    ("Ctrl+,", "Open settings"),
                    ("Esc", "Minimize the launcher and keep its taskbar icon"),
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
                        RichText::new(action)
                            .font(egui::FontId::proportional(12.0))
                            .color(theme.muted),
                    );
                });
            }
            ui.add_space(4.0);
            settings_hint(
                ui,
                theme,
                "Type `>` for a shell command, `open`/`find` for files, `settings`, or any workflow keyword. Web prefixes such as `g`, `w`, `ddg` open a search.",
            );
        });
        settings_card(ui, theme, |ui| {
            settings_heading(ui, theme, "Independence and attribution");
            ui.label(
                RichText::new("Kestrel is an independent, clean-room implementation inspired by the feature set of launcher applications. It is not affiliated with, endorsed by, or derived from the source code or visual assets of Alfred. Alfred is a trademark of Running with Crayons Ltd. Alfred workflow packages remain the work of their respective authors.")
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
        if self.pending_action.is_some()
            || self.pending_filter.is_some()
            || self.file_indexing
            || self
                .active_workflow
                .as_ref()
                .is_some_and(|active| active.waiting)
        {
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
        let show_requested = self.wake.take_show();
        let toggle_requested = self.wake.take_toggle();
        let tray_toggle_requested = self.wake.take_tray_toggle();
        let settings_requested = self.wake.take_settings();
        let activation_token = if toggle_requested || tray_toggle_requested {
            self.wake.take_toggle_token()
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
                self.hide_window(ctx);
            } else if self.hidden {
                self.show_window(ctx);
            } else {
                self.raise_window(ctx);
            }
            if !hide_for_toggle {
                if let Some(token) = activation_token.as_deref() {
                    self.apply_activation_token(ctx, frame, token);
                } else if self.hotkey.is_portal() {
                    // No portal activation token was handed over (for example
                    // an IPC show). Ask the compositor for attention as a
                    // best-effort fallback on Wayland.
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        egui::UserAttentionType::Critical,
                    ));
                }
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
        }
        self.poll_hotkey_status(ctx);
        if self.hidden {
            let (focused, minimized, interacted) = ctx.input(|input| {
                let viewport = input.viewport();
                let interacted = input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::PointerButton { .. }
                            | egui::Event::Key { .. }
                            | egui::Event::Text(_)
                            | egui::Event::PointerMoved(_)
                    )
                });
                (viewport.focused, viewport.minimized, interacted)
            });
            if focused == Some(false) || minimized == Some(true) {
                self.hidden_focus_lost = true;
            }
            if minimized != Some(true)
                && (interacted || (focused == Some(true) && self.hidden_focus_lost))
            {
                // The user restored the window via the taskbar/dock or the
                // window manager. Treat it as a fresh launcher invocation.
                self.show_window(ctx);
            } else {
                return;
            }
        }
        if self.wake.take_reload() {
            self.reload_all(ctx);
            self.show_toast(
                ToastKind::Success,
                "Reloaded configuration, apps and workflows",
            );
        }
        if !self.positioned {
            self.position_window(ctx, self.in_settings);
            if !self.positioned {
                ctx.request_repaint();
            }
        }
        self.poll_file_events(ctx);
        self.poll_clipboard_events(ctx);
        self.poll_workflow_events(ctx);
        self.poll_pending_filter(ctx);
        if self.in_settings {
            self.handle_settings_keys(ctx);
        } else {
            self.handle_launcher_keys(ctx);
        }
        if self.hidden {
            return;
        }
        let theme = Theme::from_config(&self.config);
        theme.apply(ctx);
        if self.in_settings {
            self.ui_settings(ctx, &theme);
        } else {
            self.ui_launcher(ctx, &theme);
        }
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
        RichText::new(text)
            .font(theme::bold(14.5))
            .color(theme.text),
    );
}

fn settings_hint(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(
        RichText::new(text)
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

fn settings_tab_info(tab: SettingsTab) -> (&'static str, &'static str) {
    match tab {
        SettingsTab::General => (
            "General",
            "Hotkey, search behaviour and the health of your local indexes.",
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
        SettingsTab::Workflows => (
            "Workflows",
            "Install and manage plugins. Alfred workflow packages can be imported with a clear compatibility report.",
        ),
        SettingsTab::About => (
            "About",
            "Version, shortcuts and how Kestrel relates to the tools that inspired it.",
        ),
    }
}

fn workflow_error_item(workflow_name: &str, error: &str) -> LauncherItem {
    let mut item = LauncherItem::new(
        format!("workflow:{}:error", workflow_name),
        "Workflow failed",
        truncate_chars(error, 180),
        ItemKind::Error,
        Action::Settings(Some(SettingsTab::Workflows)),
    )
    .with_badge(workflow_name.to_string())
    .with_copy_text(error.to_string());
    item.valid = true;
    item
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
    use super::{toggle_should_hide, tray_toggle_should_hide};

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
    fn tray_toggle_hides_visible_windows_even_when_unfocused() {
        assert!(tray_toggle_should_hide(false, Some(false)));
        assert!(tray_toggle_should_hide(false, None));
        assert!(!tray_toggle_should_hide(true, None));
        assert!(!tray_toggle_should_hide(false, Some(true)));
    }
}
