use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::model::{Action, LaunchSpec};
use crate::platform::open;

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub name_lower: String,
    /// Alternate display names (localized names, default English name,
    /// shortcut target names, macOS bundle display names). Matched with a high
    /// weight close to the display name.
    pub alias_lower: String,
    /// Explicit search keywords and generic category names
    /// (`Keywords`, `GenericName`). Matched slightly below alternate names.
    pub keyword_lower: String,
    /// Description/comment text, matched with a moderate weight.
    pub description_lower: String,
    /// Path-derived search text (desktop file id, executable stem, parent
    /// folder). Matched with a low weight so path coincidences do not outrank
    /// file names.
    pub path_lower: String,
    /// Lowercase pinyin initials of the searchable name/alias text, so ASCII
    /// queries such as `wx` can match `微信`.
    pub pinyin_lower: String,
    pub path: PathBuf,
    /// Present when the application can be spawned directly (Linux `.desktop`).
    pub launch: Option<LaunchSpec>,
    pub keywords: String,
    /// A PNG icon resolved from a freedesktop icon theme, when available.
    pub icon_path: Option<PathBuf>,
}

impl AppEntry {
    pub fn action(&self) -> Action {
        if let Some(spec) = &self.launch {
            Action::Launch(spec.clone())
        } else {
            Action::OpenPath(self.path.clone())
        }
    }

    pub fn icon(&self) -> Option<&Path> {
        self.icon_path.as_deref()
    }
}

const MAX_EXTRA_APP_ENTRIES: usize = 2_000;
#[cfg_attr(all(unix, not(target_os = "macos")), allow(dead_code))]
const MAX_SCANNED_APP_ENTRIES: usize = 20_000;
const MAX_APP_DIRS: usize = 100;

/// Normalize a user-supplied application folder. Relative paths are resolved
/// against the home directory so launcher working directories do not matter.
fn normalize_app_dir(input: &str) -> PathBuf {
    let expanded = crate::util::expand_tilde(input.trim());
    if expanded.is_absolute() {
        expanded
    } else {
        crate::platform::paths::home_dir().join(expanded)
    }
}

/// Curated Chinese aliases for common system apps whose desktop entries only
/// ship an English display name on many distributions. These are added to the
/// alias field so both Chinese text and pinyin (initials/full) can find them.
const SYSTEM_APP_ALIASES: &[(&[&str], &[&str])] = &[
    (&["calculator", "kcalc", "qalculate"], &["计算器"]),
    (&["calendar"], &["日历", "日程"]),
    (&["clocks", "clock"], &["时钟", "闹钟"]),
    (&["weather"], &["天气"]),
    (&["maps"], &["地图"]),
    (&["contacts"], &["联系人", "通讯录"]),
    (&["camera", "snapshot"], &["相机"]),
    (&["screenshot"], &["截图"]),
    (
        &[
            "system monitor",
            "systemmonitor",
            "gnome-system-monitor",
            "ksysguard",
        ],
        &["系统监视器", "任务管理器"],
    ),
    (&["nautilus", "file manager"], &["文件", "文件管理器"]),
    (
        &["terminal", "ptyxis", "konsole", "gnome-terminal"],
        &["终端"],
    ),
    (
        &[
            "settings",
            "preferences",
            "control center",
            "gnome-control-center",
        ],
        &["设置", "系统设置"],
    ),
    (
        &["text editor", "gedit", "kate", "texteditor"],
        &["文本编辑器", "编辑器"],
    ),
    (
        &["document viewer", "evince", "papers", "okular"],
        &["文档查看器", "阅读器"],
    ),
    (
        &["archive manager", "file roller", "ark"],
        &["归档管理器", "压缩包"],
    ),
    (
        &["software", "app store", "software center"],
        &["软件", "应用商店"],
    ),
    (
        &["disks", "disk utility", "gnome-disks"],
        &["磁盘", "磁盘管理"],
    ),
    (&["logs", "log viewer"], &["日志"]),
    (&["tweaks"], &["优化", "调整"]),
    (&["music", "rhythmbox"], &["音乐"]),
    (
        &["video", "showtime", "totem", "vlc"],
        &["视频", "视频播放器", "播放器"],
    ),
    (&["photos", "shotwell"], &["照片", "图片"]),
];

fn system_app_aliases(desktop_id: &str, name: &str) -> &'static [&'static str] {
    let mut haystack = String::with_capacity(desktop_id.len() + name.len() + 1);
    haystack.push_str(&desktop_id.to_ascii_lowercase());
    haystack.push(' ');
    haystack.push_str(&name.to_lowercase());
    for (keys, aliases) in SYSTEM_APP_ALIASES {
        if keys.iter().any(|key| haystack.contains(key)) {
            return aliases;
        }
    }
    &[]
}

/// Build pinyin search tokens (initials and full pinyin) for Han runs only.
/// ASCII text is ignored here because names, aliases and keywords are scored
/// separately; duplicating them in the pinyin field would inflate matches and
/// distort ranking.
fn app_pinyin_lower(search: &str) -> String {
    crate::pinyin::search_terms_lower(search)
}

fn default_portable_dirs() -> Vec<PathBuf> {
    let home = crate::platform::paths::home_dir();
    let mut dirs = Vec::new();
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(home.join("Applications"));
        dirs.push(home.join("AppImages"));
        dirs.push(home.join("Apps"));
    }
    #[cfg(windows)]
    {
        dirs.push(home.join("Apps"));
        dirs.push(home.join("Applications"));
    }
    dirs
}

/// Combine default portable-app folders with configured folders and the
/// `KESTREL_EXTRA_APP_DIRS` environment override (platform path separator).
fn portable_app_dirs(extra_dirs: &[String]) -> Vec<PathBuf> {
    let mut dirs = default_portable_dirs();
    let mut seen: HashSet<PathBuf> = dirs.iter().cloned().collect();
    let mut push = |dir: PathBuf| {
        if dirs.len() >= MAX_APP_DIRS {
            return;
        }
        if seen.insert(dir.clone()) {
            dirs.push(dir);
        }
    };
    for dir in extra_dirs {
        if dir.trim().is_empty() {
            continue;
        }
        push(normalize_app_dir(dir));
    }
    if let Some(env_dirs) = std::env::var_os("KESTREL_EXTRA_APP_DIRS") {
        for dir in std::env::split_paths(&env_dirs) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            push(normalize_app_dir(&dir.to_string_lossy()));
        }
    }
    dirs
}

/// Return the installed applications for the current platform, including
/// AppImages, portable executables and `KESTREL_EXTRA_APP_DIRS` folders.
pub fn scan_applications(extra_dirs: &[String]) -> Vec<AppEntry> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut entries = scan_linux_desktop_entries();
        let mut budget = MAX_EXTRA_APP_ENTRIES;
        for dir in portable_app_dirs(extra_dirs) {
            if budget == 0 {
                break;
            }
            collect_linux_portable(&dir, 3, &mut entries, &mut budget);
        }
        entries.sort_by(|a, b| {
            a.name_lower
                .cmp(&b.name_lower)
                .then_with(|| a.path.cmp(&b.path))
        });
        entries.dedup_by(|a, b| a.path == b.path);
        entries
    }
    #[cfg(target_os = "macos")]
    {
        let mut entries = scan_macos_applications(extra_dirs);
        entries.sort_by(|a, b| {
            a.name_lower
                .cmp(&b.name_lower)
                .then_with(|| a.path.cmp(&b.path))
        });
        entries.dedup_by(|a, b| a.path == b.path);
        entries
    }
    #[cfg(windows)]
    {
        let mut entries = scan_windows_applications(extra_dirs);
        entries.sort_by(|a, b| {
            a.name_lower
                .cmp(&b.name_lower)
                .then_with(|| a.path.cmp(&b.path))
        });
        entries.dedup_by(|a, b| {
            a.path
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.path.to_string_lossy())
        });
        entries
    }
}

// ---------------------------------------------------------------------------
// Linux / freedesktop.org
// ---------------------------------------------------------------------------

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(data_home).join("applications"));
    } else {
        dirs.push(crate::platform::paths::home_dir().join(".local/share/applications"));
    }
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        dirs.push(Path::new(dir).join("applications"));
    }
    // Flatpak and Snap export desktop files in well-known locations.
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(
        crate::platform::paths::home_dir().join(".local/share/flatpak/exports/share/applications"),
    );
    dirs.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
    let mut seen = HashSet::new();
    dirs.retain(|dir| seen.insert(dir.clone()));
    dirs
}

#[cfg(all(unix, not(target_os = "macos")))]
fn scan_linux_desktop_entries() -> Vec<AppEntry> {
    let mut entries = Vec::new();
    for dir in application_dirs() {
        let mut files = Vec::new();
        collect_files_with_extension(&dir, "desktop", 2, &mut files);
        for file in files {
            if let Ok(text) = fs::read_to_string(&file) {
                if let Some(entry) = parse_desktop_entry(&text, &file) {
                    entries.push(entry);
                }
            }
        }
    }
    entries
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .ok()
        .is_some_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_shared_library_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".so") || lower.contains(".so.") {
        return true;
    }
    matches!(
        Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("dylib" | "a" | "o" | "pyc" | "class" | "jar")
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn adjacent_portable_icon(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    for extension in ["png", "svg", "xpm", "jpg", "jpeg"] {
        let candidate = parent.join(format!("{stem}.{extension}"));
        if candidate.is_file() {
            if let Some(icon) = resolve_icon_file(candidate.to_string_lossy().as_ref()) {
                return Some(icon);
            }
        }
    }
    None
}

/// Build an application entry for a Linux portable binary/AppImage.
#[cfg(all(unix, not(target_os = "macos")))]
fn linux_portable_entry(path: &Path, is_appimage: bool) -> Option<AppEntry> {
    let file_name = path.file_name()?.to_str()?;
    if file_name.starts_with('.') {
        return None;
    }
    let display_name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or(file_name)
        .to_string();
    let parent_name = path
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let keywords = if is_appimage {
        "appimage".to_string()
    } else {
        String::new()
    };
    let path_lower = format!("{file_name} {parent_name}").trim().to_lowercase();
    let alias_lower = system_app_aliases(file_name, &display_name)
        .join(" ")
        .to_lowercase();
    let pinyin_lower = app_pinyin_lower(&format!("{display_name} {alias_lower} {keywords}"));
    let icon_path = adjacent_portable_icon(path);
    Some(AppEntry {
        id: format!("app:{}", path.display()),
        name_lower: display_name.to_lowercase(),
        alias_lower,
        keyword_lower: keywords.to_lowercase(),
        description_lower: String::new(),
        path_lower,
        pinyin_lower,
        name: display_name,
        path: path.to_path_buf(),
        launch: Some(LaunchSpec {
            program: path.to_string_lossy().into_owned(),
            args: Vec::new(),
            cwd: path.parent().map(Path::to_path_buf),
        }),
        keywords,
        icon_path,
    })
}

/// Return an application entry when a file-index path is a portable app that
/// should behave like a scanned application rather than a generic file.
pub fn file_app_entry(path: &Path, is_dir: bool) -> Option<AppEntry> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if is_dir {
            return None;
        }
        let is_appimage = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("appimage"));
        if !is_appimage || !is_executable_file(path) {
            return None;
        }
        linux_portable_entry(path, true)
    }
    #[cfg(windows)]
    {
        if is_dir {
            return None;
        }
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase());
        if !matches!(ext.as_deref(), Some("exe") | Some("lnk") | Some("url")) {
            return None;
        }
        windows_entry_for_path(path, ext.as_deref().unwrap_or(""))
    }
    #[cfg(target_os = "macos")]
    {
        if !is_dir
            || !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            return None;
        }
        macos_app_entry(path)
    }
}

/// Scan a configured/default portable-app folder. Only `.AppImage`/executable
/// files and desktop entries are considered; symlinks and hidden items are
/// skipped and the recursion depth/entry count is bounded.
#[cfg(all(unix, not(target_os = "macos")))]
fn collect_linux_portable(dir: &Path, depth: u8, out: &mut Vec<AppEntry>, budget: &mut usize) {
    if depth == 0 || *budget == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        if *budget == 0 {
            break;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let file_name = entry.file_name();
        let file_name_text = file_name.to_string_lossy().into_owned();
        if file_name_text.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            collect_linux_portable(&path, depth - 1, out, budget);
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase());
        if extension.as_deref() == Some("desktop") {
            if let Ok(text) = fs::read_to_string(&path) {
                if let Some(entry) = parse_desktop_entry(&text, &path) {
                    *budget = (*budget).saturating_sub(1);
                    out.push(entry);
                }
            }
            continue;
        }
        let is_appimage = extension.as_deref() == Some("appimage");
        if is_appimage {
            if !is_executable_file(&path) {
                continue;
            }
        } else if !is_executable_file(&path) || is_shared_library_name(&file_name_text) {
            continue;
        }
        if let Some(entry) = linux_portable_entry(&path, is_appimage) {
            out.push(entry);
            *budget = (*budget).saturating_sub(1);
        }
    }
}

#[allow(dead_code)]
fn collect_files_with_extension(dir: &Path, extension: &str, depth: u8, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_files_with_extension(&path, extension, depth - 1, out);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        {
            out.push(path);
        }
    }
}

/// Cap translated metadata folded into search text so large multi-language
/// comments do not dominate matching or memory use.
const MAX_APP_ALIAS_CHARS: usize = 512;
const MAX_APP_KEYWORD_CHARS: usize = 512;
const MAX_APP_DESCRIPTION_CHARS: usize = 512;
const MAX_APP_PATH_CHARS: usize = 512;

fn append_search_text(target: &mut String, used: &mut usize, limit: usize, value: &str) {
    if value.is_empty() {
        return;
    }
    let separator = usize::from(!target.is_empty());
    let remaining = limit.saturating_sub(*used + separator);
    if remaining == 0 {
        return;
    }
    let mut cut = remaining.min(value.len());
    while cut > 0 && !value.is_char_boundary(cut) {
        cut -= 1;
    }
    if cut == 0 {
        return;
    }
    if separator == 1 {
        target.push(' ');
        *used += 1;
    }
    target.push_str(&value[..cut]);
    *used += cut;
}

/// Parse one freedesktop desktop entry. Returns `None` for hidden, non-application
/// or malformed entries.
pub fn parse_desktop_entry(text: &str, path: &Path) -> Option<AppEntry> {
    let locale = current_locale();
    let mut alias_text = String::new();
    let mut alias_used = 0usize;
    let mut keyword_text = String::new();
    let mut keyword_used = 0usize;
    let mut description_text = String::new();
    let mut description_used = 0usize;
    let mut name: Option<String> = None;
    let mut localized_names: HashMap<String, String> = HashMap::new();
    let mut exec: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut keywords = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut entry_type = "Application".to_string();
    let mut try_exec: Option<String> = None;
    let mut working_dir: Option<String> = None;
    let mut in_main_section = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_main_section = line == "[Desktop Entry]";
            continue;
        }
        if !in_main_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "Name" => name = Some(value.to_string()),
            "Exec" => exec = Some(value.to_string()),
            "Icon" => icon = Some(value.to_string()),
            "Keywords" => keywords = value.replace(';', " "),
            "NoDisplay" => no_display = value.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = value.eq_ignore_ascii_case("true"),
            "Terminal" => terminal = value.eq_ignore_ascii_case("true"),
            "Type" => entry_type = value.to_string(),
            "TryExec" => try_exec = Some(value.to_string()),
            "Path" => working_dir = Some(value.to_string()),
            _ => {
                // Localized names, generic names and keywords are high-value
                // aliases. Comments are description text, and translated
                // descriptions are only kept for the active locale so a file
                // with dozens of translations stays compact.
                if let Some(inner) = key.strip_prefix("Name[").and_then(|k| k.strip_suffix(']')) {
                    if !value.is_empty() {
                        localized_names.insert(inner.to_string(), value.to_string());
                        append_search_text(
                            &mut alias_text,
                            &mut alias_used,
                            MAX_APP_ALIAS_CHARS,
                            value,
                        );
                    }
                } else if let Some(inner) = key
                    .strip_prefix("GenericName[")
                    .and_then(|k| k.strip_suffix(']'))
                {
                    if !value.is_empty() && locale_matches(inner, locale.as_deref()) {
                        append_search_text(
                            &mut keyword_text,
                            &mut keyword_used,
                            MAX_APP_KEYWORD_CHARS,
                            value,
                        );
                    }
                } else if let Some(inner) = key
                    .strip_prefix("Comment[")
                    .and_then(|k| k.strip_suffix(']'))
                {
                    if !value.is_empty() && locale_matches(inner, locale.as_deref()) {
                        append_search_text(
                            &mut description_text,
                            &mut description_used,
                            MAX_APP_DESCRIPTION_CHARS,
                            value,
                        );
                    }
                } else if key.starts_with("GenericName") {
                    if !value.is_empty() && !value.eq_ignore_ascii_case("true") {
                        append_search_text(
                            &mut keyword_text,
                            &mut keyword_used,
                            MAX_APP_KEYWORD_CHARS,
                            value,
                        );
                    }
                } else if key.starts_with("X-GNOME-FullName") {
                    if !value.is_empty() && !value.eq_ignore_ascii_case("true") {
                        append_search_text(
                            &mut alias_text,
                            &mut alias_used,
                            MAX_APP_ALIAS_CHARS,
                            value,
                        );
                    }
                } else if key.starts_with("Comment") {
                    if !value.is_empty() && !value.eq_ignore_ascii_case("true") {
                        append_search_text(
                            &mut description_text,
                            &mut description_used,
                            MAX_APP_DESCRIPTION_CHARS,
                            value,
                        );
                    }
                } else if let Some(rest) = key.strip_prefix("Keywords[") {
                    if let Some(inner) = rest.strip_suffix(']') {
                        if !value.is_empty() && locale_matches(inner, locale.as_deref()) {
                            append_search_text(
                                &mut keyword_text,
                                &mut keyword_used,
                                MAX_APP_KEYWORD_CHARS,
                                &value.replace(';', " "),
                            );
                        }
                    }
                }
            }
        }
    }
    if no_display || hidden || entry_type != "Application" {
        return None;
    }
    let default_name = name?.trim().to_string();
    if default_name.is_empty() {
        return None;
    }
    let name = localized_name_for_locale(&localized_names).unwrap_or_else(|| default_name.clone());
    if let Some(try_exec) = &try_exec {
        if !try_exec.is_empty() && !open::command_exists(try_exec) {
            return None;
        }
    }
    let exec = exec?;
    let tokens = parse_exec_line(&exec);
    if tokens.is_empty() {
        return None;
    }
    let (program, mut args) = (tokens[0].clone(), tokens[1..].to_vec());
    // A desktop entry's `Path` is the program's working directory. Only use it
    // when it is a real absolute directory; otherwise `open::launch` falls
    // back to the user's home directory instead of Kestrel's own folder.
    let working_dir = working_dir
        .map(|dir| crate::util::expand_tilde(dir.trim()))
        .filter(|dir| dir.is_absolute() && dir.is_dir());
    let launch = if terminal {
        wrap_in_terminal(&program, &args, working_dir)
    } else {
        Some(LaunchSpec {
            program,
            args: args.split_off(0),
            cwd: working_dir,
        })
    };
    let program = launch
        .as_ref()
        .map(|spec| spec.program.as_str())
        .unwrap_or("");
    let mut alias_lower = String::new();
    let mut alias_budget = 0usize;
    if !default_name.eq_ignore_ascii_case(&name) {
        append_search_text(
            &mut alias_lower,
            &mut alias_budget,
            MAX_APP_ALIAS_CHARS,
            &default_name,
        );
    }
    let desktop_id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    for alias in system_app_aliases(desktop_id, &name) {
        append_search_text(
            &mut alias_lower,
            &mut alias_budget,
            MAX_APP_ALIAS_CHARS,
            alias,
        );
    }
    append_search_text(
        &mut alias_lower,
        &mut alias_budget,
        MAX_APP_ALIAS_CHARS,
        &alias_text,
    );
    let alias_lower = alias_lower.to_lowercase();
    let mut keyword_lower = String::new();
    let mut keyword_budget = 0usize;
    append_search_text(
        &mut keyword_lower,
        &mut keyword_budget,
        MAX_APP_KEYWORD_CHARS,
        &keywords,
    );
    append_search_text(
        &mut keyword_lower,
        &mut keyword_budget,
        MAX_APP_KEYWORD_CHARS,
        &keyword_text,
    );
    let keyword_lower = keyword_lower.to_lowercase();
    let description_lower = description_text.to_lowercase();
    let mut path_lower = String::new();
    let mut path_budget = 0usize;
    if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
        append_search_text(&mut path_lower, &mut path_budget, MAX_APP_PATH_CHARS, stem);
    }
    if let Some(stem) = Path::new(program)
        .file_stem()
        .and_then(|stem| stem.to_str())
    {
        if !path_lower.to_lowercase().contains(&stem.to_lowercase()) {
            append_search_text(&mut path_lower, &mut path_budget, MAX_APP_PATH_CHARS, stem);
        }
    }
    let path_lower = path_lower.to_lowercase();
    let pinyin_source = format!("{name} {alias_lower} {keyword_lower}");
    let icon_path = icon.as_deref().and_then(resolve_icon_file);
    let id = format!("app:{}", path.display());
    Some(AppEntry {
        id,
        name_lower: name.to_lowercase(),
        alias_lower,
        keyword_lower,
        description_lower,
        path_lower,
        pinyin_lower: app_pinyin_lower(&pinyin_source),
        name,
        path: path.to_path_buf(),
        launch,
        keywords,
        icon_path,
    })
}

/// Normalize the active locale (`zh_CN.UTF-8` → `zh_CN`), ignoring C/POSIX.
fn current_locale() -> Option<String> {
    let raw = std::env::var("LC_ALL")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var("LC_MESSAGES")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| std::env::var("LANG").ok().filter(|value| !value.is_empty()))?;
    let base = raw
        .split('.')
        .next()
        .unwrap_or("")
        .split('@')
        .next()
        .unwrap_or("");
    if base.is_empty() || base.eq_ignore_ascii_case("c") || base.eq_ignore_ascii_case("posix") {
        None
    } else {
        Some(base.to_string())
    }
}

fn locale_matches(candidate: &str, locale: Option<&str>) -> bool {
    let Some(locale) = locale else {
        return false;
    };
    if candidate.eq_ignore_ascii_case(locale) {
        return true;
    }
    let language = locale.split('_').next().unwrap_or(locale);
    candidate.eq_ignore_ascii_case(language)
}

/// Select the user's locale variant such as `Name[zh_CN]`, falling back to the
/// language-only key (`Name[zh]`).
fn localized_name_for_locale(names: &HashMap<String, String>) -> Option<String> {
    let base = current_locale()?;
    if let Some(value) = names
        .iter()
        .find_map(|(locale, value)| locale.eq_ignore_ascii_case(&base).then(|| value.clone()))
    {
        return Some(value);
    }
    let language = base.split('_').next().unwrap_or(&base);
    names
        .iter()
        .find_map(|(locale, value)| locale.eq_ignore_ascii_case(language).then(|| value.clone()))
}

#[derive(Clone, Debug)]
struct IconCandidate {
    path: PathBuf,
    theme_rank: usize,
    root_rank: usize,
    png: bool,
    symbolic: bool,
    size: u32,
}

struct IconIndex {
    by_name: HashMap<String, Vec<IconCandidate>>,
}

impl IconIndex {
    fn build(theme_roots: &[PathBuf], preferred: &[String], pixmap_roots: &[PathBuf]) -> Self {
        let mut theme_paths: HashMap<String, Vec<(PathBuf, usize)>> = HashMap::new();
        for (root_rank, root) in theme_roots.iter().enumerate() {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_lowercase) else {
                    continue;
                };
                theme_paths
                    .entry(name)
                    .or_default()
                    .push((entry.path(), root_rank));
            }
        }

        let mut ordered: Vec<String> = Vec::new();
        let push_theme = |name: &str, ordered: &mut Vec<String>| {
            let name = name.to_lowercase();
            if theme_paths.contains_key(&name) && !ordered.contains(&name) {
                ordered.push(name);
            }
        };
        for name in preferred {
            push_theme(name, &mut ordered);
        }
        push_theme("hicolor", &mut ordered);
        let mut remaining: BTreeSet<String> = theme_paths.keys().cloned().collect();
        for name in &ordered {
            remaining.remove(name);
        }
        ordered.extend(remaining);

        let mut by_name: HashMap<String, Vec<IconCandidate>> = HashMap::new();
        for (theme_rank, name) in ordered.iter().enumerate() {
            let Some(paths) = theme_paths.get(name) else {
                continue;
            };
            for (path, root_rank) in paths {
                collect_theme_icons(path, theme_rank, *root_rank, &mut by_name, 0);
            }
        }
        for (root_rank, root) in pixmap_roots.iter().enumerate() {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    add_icon_candidate(&path, ordered.len(), root_rank, &mut by_name);
                }
            }
        }
        // Some packages drop a loose icon next to the theme directories
        // (for example /usr/share/icons/nvtop.svg).
        for (root_rank, root) in theme_roots.iter().enumerate() {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    add_icon_candidate(&path, ordered.len(), root_rank, &mut by_name);
                }
            }
        }
        for candidates in by_name.values_mut() {
            candidates.sort_by_key(|candidate| {
                (
                    // Prefer any real PNG/JPEG over SVG so a themed PNG does
                    // not force a conversion just because of theme order.
                    !candidate.png,
                    candidate.theme_rank,
                    candidate.root_rank,
                    candidate.symbolic,
                    icon_size_rank(candidate.size),
                )
            });
        }
        Self { by_name }
    }

    fn lookup(&self, name: &str) -> Option<PathBuf> {
        let name = strip_icon_extension(name).to_lowercase();
        let candidates = self.by_name.get(&name)?;
        for candidate in candidates {
            let is_svg = candidate
                .path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
            if !is_svg {
                return Some(candidate.path.clone());
            }
            if let Some(png) = rasterize_svg_icon(&candidate.path) {
                return Some(png);
            }
        }
        None
    }
}

fn icon_size_rank(size: u32) -> u8 {
    match size {
        128 => 0,
        256 => 1,
        96 => 2,
        64 => 3,
        512 => 4,
        48 => 5,
        32 => 6,
        24 => 7,
        22 => 8,
        16 => 9,
        0 => 10,
        value if value >= 128 => 11,
        _ => 12,
    }
}

fn collect_theme_icons(
    theme_root: &Path,
    theme_rank: usize,
    root_rank: usize,
    by_name: &mut HashMap<String, Vec<IconCandidate>>,
    _depth: usize,
) {
    // Application icons may live under apps/, devices/, status/ or other
    // categories depending on the theme; index the whole theme directory.
    collect_all_icons(theme_root, theme_rank, root_rank, by_name, 0);
}

fn collect_all_icons(
    dir: &Path,
    theme_rank: usize,
    root_rank: usize,
    by_name: &mut HashMap<String, Vec<IconCandidate>>,
    depth: usize,
) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_all_icons(&path, theme_rank, root_rank, by_name, depth + 1);
        } else if path.is_file() {
            add_icon_candidate(&path, theme_rank, root_rank, by_name);
        }
    }
}

fn add_icon_candidate(
    path: &Path,
    theme_rank: usize,
    root_rank: usize,
    by_name: &mut HashMap<String, Vec<IconCandidate>>,
) {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let png = matches!(extension.as_str(), "png" | "jpg" | "jpeg");
    if !png && extension != "svg" {
        return;
    }
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return;
    };
    let stem_lower = stem.to_lowercase();
    let symbolic = stem_lower.ends_with("-symbolic")
        || path.components().any(|component| {
            component
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case("symbolic")
        });
    let size = icon_size_from_path(path);
    let candidate = IconCandidate {
        path: path.to_path_buf(),
        theme_rank,
        root_rank,
        png,
        symbolic,
        size,
    };
    let insert = |name: String, by_name: &mut HashMap<String, Vec<IconCandidate>>| {
        by_name.entry(name).or_default().push(candidate.clone());
    };
    insert(stem_lower.clone(), by_name);
    if let Some(base) = stem_lower.strip_suffix("-symbolic") {
        if !base.is_empty() {
            insert(base.to_string(), by_name);
        }
    }
}

fn icon_size_from_path(path: &Path) -> u32 {
    for component in path.components().rev() {
        let text = component.as_os_str().to_string_lossy();
        let lower = text.to_ascii_lowercase();
        if lower == "scalable" {
            return 256;
        }
        if let Some((width, height_and_scale)) = lower.split_once('x') {
            if let Ok(width) = width.parse::<u32>() {
                let scale = if height_and_scale.contains("@2") {
                    2
                } else if height_and_scale.contains("@3") {
                    3
                } else {
                    1
                };
                return width.saturating_mul(scale);
            }
        }
    }
    0
}

fn strip_icon_extension(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for extension in [".png", ".svg", ".jpg", ".jpeg", ".xpm"] {
        if lower.ends_with(extension) {
            return &name[..name.len() - extension.len()];
        }
    }
    name
}

fn icon_data_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        roots.push(PathBuf::from(data_home));
    } else {
        roots.push(crate::platform::paths::home_dir().join(".local/share"));
    }
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        roots.push(PathBuf::from(dir));
    }
    roots.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    roots.push(crate::platform::paths::home_dir().join(".local/share/flatpak/exports/share"));
    roots.push(PathBuf::from("/var/lib/snapd/desktop"));
    roots
}

fn preferred_icon_themes() -> Vec<String> {
    let mut themes = Vec::new();
    let mut push = |theme: &str| {
        let theme = theme.trim().trim_matches('"').trim_matches('\'').trim();
        if !theme.is_empty()
            && !themes
                .iter()
                .any(|item: &String| item.eq_ignore_ascii_case(theme))
        {
            themes.push(theme.to_string());
        }
    };
    if let Ok(gtk_theme) = std::env::var("GTK_THEME") {
        push(gtk_theme.split(':').next().unwrap_or(""));
    }
    let home = crate::platform::paths::home_dir();
    for config in [
        home.join(".config/gtk-4.0/settings.ini"),
        home.join(".config/gtk-3.0/settings.ini"),
        home.join(".config/gtk-2.0/gtkrc"),
    ] {
        if let Ok(text) = fs::read_to_string(&config) {
            for line in text.lines() {
                let line = line.trim();
                if let Some((key, value)) = line.split_once('=') {
                    if key.trim() == "gtk-icon-theme-name" {
                        push(value);
                    }
                }
            }
        }
    }
    if let Ok(text) = fs::read_to_string(home.join(".config/kdeglobals")) {
        let mut in_icons = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_icons = line.eq_ignore_ascii_case("[Icons]");
            } else if in_icons {
                if let Some((key, value)) = line.split_once('=') {
                    if key.trim() == "Theme" {
                        push(value);
                    }
                }
            }
        }
    }
    if let Ok(desktop) = std::env::var("XDG_CURRENT_DESKTOP") {
        let desktop = desktop.to_lowercase();
        if desktop.contains("kde") {
            push("breeze");
        }
        if desktop.contains("ubuntu") {
            push("Yaru");
        }
        if desktop.contains("gnome") {
            push("Adwaita");
            push("Yaru");
        }
    }
    themes
}

type IconIndexCache = OnceLock<Mutex<Option<(String, Arc<IconIndex>)>>>;

fn icon_index() -> Arc<IconIndex> {
    static CACHE: IconIndexCache = OnceLock::new();
    let themes = preferred_icon_themes();
    let data_roots = icon_data_roots();
    let mut theme_roots = vec![crate::platform::paths::home_dir().join(".icons")];
    let mut pixmap_roots = Vec::new();
    for root in &data_roots {
        theme_roots.push(root.join("icons"));
        pixmap_roots.push(root.join("pixmaps"));
    }
    let key = format!("{themes:?}|{theme_roots:?}");
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_key, index)) = guard.as_ref() {
        if cached_key == &key {
            return index.clone();
        }
    }
    let index = Arc::new(IconIndex::build(&theme_roots, &themes, &pixmap_roots));
    *guard = Some((key, index.clone()));
    index
}

/// Resolve a freedesktop `Icon=` value to an image file. PNG/JPEG files are
/// returned directly; SVG icons are rasterized into the app icon cache.
fn resolve_icon_file(icon: &str) -> Option<PathBuf> {
    let icon = icon.trim();
    if icon.is_empty() {
        return None;
    }
    let direct = Path::new(icon);
    if direct.is_absolute() {
        if !direct.is_file() {
            return None;
        }
        let extension = direct
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if extension == "svg" {
            return rasterize_svg_icon(direct);
        }
        return matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "xpm")
            .then(|| direct.to_path_buf());
    }
    if icon.contains('/') {
        return None;
    }
    icon_index().lookup(icon)
}

fn rasterize_svg_icon(svg: &Path) -> Option<PathBuf> {
    let metadata = fs::metadata(svg).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&svg.to_string_lossy().to_string(), &mut hasher);
    std::hash::Hash::hash(&metadata.len(), &mut hasher);
    if let Ok(modified) = metadata.modified() {
        if let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH) {
            std::hash::Hash::hash(&duration.as_nanos(), &mut hasher);
        }
    }
    let cache_path = crate::platform::paths::cache_dir()
        .join("app-icons")
        .join(format!(
            "linux-svg-{:016x}.png",
            std::hash::Hasher::finish(&hasher)
        ));
    if cache_path.is_file() {
        return image::open(&cache_path).ok().map(|_| cache_path);
    }
    let parent = cache_path.parent()?;
    fs::create_dir_all(parent).ok()?;
    let _ = fs::remove_file(&cache_path);
    let svg_os = svg.as_os_str();
    let out_os = cache_path.as_os_str();
    let rsvg =
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/bin/rsvg-convert"));
    let mut rsvg_commands: Vec<PathBuf> = Vec::new();
    if let Some(path) = rsvg {
        rsvg_commands.push(path);
    }
    rsvg_commands.push(PathBuf::from("rsvg-convert"));
    for command in rsvg_commands {
        let status = std::process::Command::new(&command)
            .args(["-w", "128", "-h", "128", "-o"])
            .arg(out_os)
            .arg(svg_os)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if valid_icon_png(
            &cache_path,
            status.ok().is_some_and(|status| status.success()),
        ) {
            return Some(cache_path);
        }
    }
    let attempts: Vec<(&str, Vec<std::ffi::OsString>)> = vec![
        (
            "magick",
            vec![
                "-background".into(),
                "none".into(),
                svg_os.into(),
                "-resize".into(),
                "128x128".into(),
                out_os.into(),
            ],
        ),
        (
            "convert",
            vec![
                "-background".into(),
                "none".into(),
                svg_os.into(),
                "-resize".into(),
                "128x128".into(),
                out_os.into(),
            ],
        ),
        (
            "inkscape",
            vec![
                "--export-type=png".into(),
                format!("--export-filename={}", cache_path.display()).into(),
                "--export-width=128".into(),
                svg_os.into(),
            ],
        ),
    ];
    for (command, args) in attempts {
        let status = std::process::Command::new(command)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if valid_icon_png(
            &cache_path,
            status.ok().is_some_and(|status| status.success()),
        ) {
            return Some(cache_path);
        }
    }
    let _ = fs::remove_file(&cache_path);
    None
}

fn valid_icon_png(path: &Path, status_ok: bool) -> bool {
    if !status_ok || !path.is_file() {
        return false;
    }
    image::open(path).is_ok()
}

fn wrap_in_terminal(program: &str, args: &[String], cwd: Option<PathBuf>) -> Option<LaunchSpec> {
    let terminal = [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "kitty",
        "alacritty",
        "xterm",
    ]
    .into_iter()
    .find(|candidate| open::command_exists(candidate));
    let Some(terminal) = terminal else {
        return Some(LaunchSpec {
            program: program.to_string(),
            args: args.to_vec(),
            cwd,
        });
    };
    let mut terminal_args = Vec::new();
    if terminal == "gnome-terminal" {
        terminal_args.push("--".to_string());
    } else {
        terminal_args.push("-e".to_string());
    }
    terminal_args.push(program.to_string());
    terminal_args.extend(args.iter().cloned());
    Some(LaunchSpec {
        program: terminal.to_string(),
        args: terminal_args,
        cwd,
    })
}

/// Parse a desktop entry Exec value. Handles quotes, backslash escapes and
/// `%f`-style field codes. Environment assignments and a leading `env` are
/// stripped.
pub fn parse_exec_line(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = exec.chars().peekable();
    let mut has_token = false;
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    has_token = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        has_token = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has_token || !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                c => {
                    current.push(c);
                    has_token = true;
                }
            },
        }
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    let mut cleaned = Vec::new();
    for token in tokens {
        let token = strip_field_codes(&token);
        if !token.is_empty() {
            cleaned.push(token);
        }
    }
    // Drop `env` and VAR=value prefixes.
    while let Some(first) = cleaned.first() {
        if first == "env"
            || (first.contains('=') && !first.starts_with('/') && !first.starts_with('.'))
        {
            cleaned.remove(0);
        } else {
            break;
        }
    }
    cleaned
}

fn strip_field_codes(token: &str) -> String {
    let mut out = String::new();
    let mut chars = token.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('%') => {
                chars.next();
                out.push('%');
            }
            Some(code) if "fFuUdDnNickvm".contains(code) => {
                chars.next();
            }
            _ => out.push('%'),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// macOS
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn scan_macos_applications(extra_dirs: &[String]) -> Vec<AppEntry> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
        crate::platform::paths::home_dir().join("Applications"),
    ];
    for dir in portable_app_dirs(extra_dirs) {
        if !roots.contains(&dir) {
            roots.push(dir);
        }
    }
    let mut entries = Vec::new();
    let mut budget = MAX_SCANNED_APP_ENTRIES;
    for root in roots {
        if budget == 0 {
            break;
        }
        scan_macos_dir(&root, 2, &mut entries, &mut budget);
    }
    entries
}

#[cfg(target_os = "macos")]
fn macos_app_entry(path: &Path) -> Option<AppEntry> {
    let fallback_name = path.file_stem().and_then(|stem| stem.to_str())?;
    let metadata = macos_app_metadata(path, fallback_name);
    let name = metadata.display_name;
    let mut alias_parts = vec![fallback_name.to_string()];
    alias_parts.extend(metadata.search_extra.iter().cloned());
    alias_parts.extend(
        system_app_aliases(fallback_name, &name)
            .iter()
            .map(|alias| (*alias).to_string()),
    );
    let alias_lower = alias_parts.join(" ").to_lowercase();
    let keyword_lower = String::new();
    let description_lower = String::new();
    let path_lower = metadata.path_extra.join(" ").to_lowercase();
    let pinyin_lower = app_pinyin_lower(&format!("{name} {alias_lower}"));
    let id = format!("app:{}", path.display());
    let icon_path = macos_app_icon(path);
    Some(AppEntry {
        id,
        name_lower: name.to_lowercase(),
        alias_lower,
        keyword_lower,
        description_lower,
        path_lower,
        pinyin_lower,
        name,
        path: path.to_path_buf(),
        launch: None,
        keywords: String::new(),
        icon_path,
    })
}

#[cfg(target_os = "macos")]
fn scan_macos_dir(dir: &Path, depth: u8, out: &mut Vec<AppEntry>, budget: &mut usize) {
    if depth == 0 || *budget == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        if *budget == 0 {
            break;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let is_dir = file_type.is_dir();
        if !is_dir {
            continue;
        }
        let is_app = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
        if is_app {
            if let Some(entry) = macos_app_entry(&path) {
                out.push(entry);
                *budget = (*budget).saturating_sub(1);
            }
        } else {
            scan_macos_dir(&path, depth - 1, out, budget);
        }
    }
}

#[cfg(target_os = "macos")]
struct MacAppMetadata {
    display_name: String,
    search_extra: Vec<String>,
    path_extra: Vec<String>,
}

/// Read bundle metadata from `Info.plist` and localized `InfoPlist.strings`
/// files. The shell search knows an app by its display name as well as its
/// executable/product name; macOS bundles carry the same information.
#[cfg(target_os = "macos")]
fn macos_app_metadata(app_path: &Path, fallback_name: &str) -> MacAppMetadata {
    let mut display_name = fallback_name.to_string();
    let mut search_extra: Vec<String> = Vec::new();
    let mut path_extra: Vec<String> = Vec::new();
    let contents = app_path.join("Contents");
    if let Ok(bytes) = fs::read(contents.join("Info.plist")) {
        if let Ok(info) = plist::Value::from_reader(std::io::Cursor::new(bytes)) {
            if let Some(dict) = info.as_dictionary() {
                let get = |key: &str| {
                    dict.get(key)
                        .and_then(|value| value.as_string())
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                };
                if let Some(display) = get("CFBundleDisplayName") {
                    display_name = display.clone();
                    search_extra.push(display);
                } else if let Some(name) = get("CFBundleName") {
                    display_name = name.clone();
                    search_extra.push(name);
                }
                if let Some(value) = get("CFBundleName") {
                    search_extra.push(value);
                }
                for key in ["CFBundleExecutable", "CFBundleIdentifier"] {
                    if let Some(value) = get(key) {
                        path_extra.push(value);
                    }
                }
            }
        }
    }
    // Localized display names live in Resources/<lang>.lproj/InfoPlist.strings.
    let resources = contents.join("Resources");
    if let Ok(entries) = fs::read_dir(&resources) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("lproj") {
                continue;
            }
            let strings = path.join("InfoPlist.strings");
            let Ok(text) = fs::read_to_string(&strings) else {
                continue;
            };
            for line in text.lines() {
                let Some((key, rest)) = line.split_once('=') else {
                    continue;
                };
                if key.trim() != "CFBundleDisplayName" && key.trim() != "CFBundleName" {
                    continue;
                }
                let value = rest
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .trim_matches('"')
                    .trim();
                if !value.is_empty() {
                    search_extra.push(value.to_string());
                }
            }
        }
    }
    MacAppMetadata {
        display_name,
        search_extra,
        path_extra,
    }
}

/// Locate an app's `.icns` (preferring `CFBundleIconFile` from Info.plist) and
/// cache it as a PNG that the launcher can decode like any other app icon.
#[cfg(target_os = "macos")]
fn macos_app_icon(app_path: &Path) -> Option<PathBuf> {
    let resources = app_path.join("Contents").join("Resources");
    let mut icns: Option<PathBuf> = None;
    if let Ok(info_bytes) = fs::read(app_path.join("Contents").join("Info.plist")) {
        if let Ok(info) = plist::Value::from_reader(std::io::Cursor::new(info_bytes)) {
            if let Some(dict) = info.as_dictionary() {
                if let Some(icon) = dict
                    .get("CFBundleIconFile")
                    .and_then(|value| value.as_string())
                {
                    let icon = icon.trim();
                    let candidates = [resources.join(icon), resources.join(format!("{icon}.icns"))];
                    icns = candidates.into_iter().find(|candidate| candidate.is_file());
                }
            }
        }
    }
    if icns.is_none() {
        if let Ok(read_dir) = fs::read_dir(&resources) {
            icns = read_dir.flatten().map(|entry| entry.path()).find(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("icns"))
            });
        }
    }
    let icns = icns?;
    let source_name = app_path.display().to_string();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&source_name, &mut hash);
    let cache_path = crate::platform::paths::cache_dir()
        .join("app-icons")
        .join(format!(
            "macos-{:016x}.png",
            std::hash::Hasher::finish(&hash)
        ));
    if cache_path.is_file() {
        return Some(cache_path);
    }
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = fs::read(&icns) {
        if let Some(png) = extract_png_from_icns(&bytes) {
            if fs::write(&cache_path, png).is_ok() {
                return Some(cache_path);
            }
        }
    }
    // Fall back to the macOS `sips` converter for older ICNS variants.
    let status = std::process::Command::new("sips")
        .args(["-s", "format", "png"])
        .arg(&icns)
        .arg("--out")
        .arg(&cache_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if status.is_ok_and(|status| status.success()) && cache_path.is_file() {
        Some(cache_path)
    } else {
        None
    }
}

/// Extract the largest embedded PNG from an Apple ICNS container, if present.
/// Modern ICNS files store PNG (or JPEG 2000) payloads tagged ic07..ic14.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn extract_png_from_icns(bytes: &[u8]) -> Option<Vec<u8>> {
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    const PREFERRED: [&[u8; 4]; 8] = [
        b"ic10", b"ic09", b"ic14", b"ic13", b"ic08", b"ic12", b"ic07", b"ic11",
    ];
    if bytes.len() < 8 || &bytes[..4] != b"icns" {
        return None;
    }
    let total = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    let end = total.min(bytes.len());
    let mut best: Option<(usize, Vec<u8>)> = None;
    let mut offset = 8;
    while offset + 8 <= end {
        let tag = &bytes[offset..offset + 4];
        let length = u32::from_be_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        if length < 8 || offset + length > end {
            break;
        }
        let data = &bytes[offset + 8..offset + length];
        if data.starts_with(&PNG_MAGIC) {
            let rank = PREFERRED
                .iter()
                .position(|preferred| *preferred == tag)
                .unwrap_or(usize::MAX);
            let replace = match &best {
                None => true,
                Some((best_rank, best_data)) => rank < *best_rank || data.len() > best_data.len(),
            };
            if replace {
                best = Some((rank, data.to_vec()));
            }
        }
        offset += length;
    }
    best.map(|(_, data)| data)
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn scan_windows_applications(extra_dirs: &[String]) -> Vec<AppEntry> {
    let mut roots: Vec<(PathBuf, u8)> = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData") {
        roots.push((
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            5,
        ));
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        roots.push((
            PathBuf::from(&app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            5,
        ));
        roots.push((
            PathBuf::from(&app_data)
                .join("Microsoft")
                .join("Internet Explorer")
                .join("Quick Launch")
                .join("User Pinned")
                .join("TaskBar"),
            2,
        ));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push((
            PathBuf::from(local).join("Microsoft").join("WindowsApps"),
            2,
        ));
    }
    for key in ["USERPROFILE", "PUBLIC"] {
        if let Some(base) = std::env::var_os(key) {
            let desktop = PathBuf::from(base).join("Desktop");
            if desktop.is_dir() {
                roots.push((desktop, 2));
            }
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let onedrive_desktop = PathBuf::from(profile).join("OneDrive").join("Desktop");
        if onedrive_desktop.is_dir() {
            roots.push((onedrive_desktop, 2));
        }
    }
    let mut entries = Vec::new();
    let mut budget = MAX_SCANNED_APP_ENTRIES;
    for (root, depth) in roots {
        if budget == 0 {
            break;
        }
        derive_windows_entries(&root, depth, &mut entries, &mut budget);
    }
    let mut extra_budget = MAX_EXTRA_APP_ENTRIES;
    for root in portable_app_dirs(extra_dirs) {
        if extra_budget == 0 {
            break;
        }
        derive_windows_entries(&root, 3, &mut entries, &mut extra_budget);
    }
    // Many Start Menu entries are shortcuts with the same target/name. Keep the
    // first occurrence by lowercase name to avoid a noisy list.
    let mut seen = HashSet::new();
    entries.retain(|entry| seen.insert(entry.name_lower.clone()));
    resolve_windows_icons(&mut entries);
    entries
}

#[cfg(windows)]
static ICON_WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(windows)]
struct IconWorkerGuard;

#[cfg(windows)]
impl Drop for IconWorkerGuard {
    fn drop(&mut self) {
        ICON_WORKERS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Resolve cached icons immediately and extract uncached icons in parallel on
/// background workers with a bounded deadline. Shell icon lookup for a broken
/// shortcut can block inside a shell extension; the scan must still finish and
/// the process-wide worker count stays bounded.
#[cfg(windows)]
fn resolve_windows_icons(entries: &mut [AppEntry]) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const MAX_WORKERS: usize = 8;
    const ICON_TIMEOUT: Duration = Duration::from_secs(8);

    if entries.is_empty() {
        return;
    }
    let mut icons: Vec<Option<PathBuf>> = vec![None; entries.len()];
    let mut pending: Vec<(usize, PathBuf)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let cached = windows_icon_cache_path(&entry.path);
        if cached.is_file() {
            icons[index] = Some(cached);
        } else {
            pending.push((index, entry.path.clone()));
        }
    }
    if pending.is_empty() {
        for (entry, icon) in entries.iter_mut().zip(icons) {
            entry.icon_path = icon;
        }
        return;
    }
    let free_workers = MAX_WORKERS
        .saturating_sub(ICON_WORKERS.load(Ordering::SeqCst))
        .min(pending.len());
    if free_workers > 0 {
        let workers = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(4)
            .clamp(2, MAX_WORKERS)
            .min(free_workers);
        let sources: Arc<[(usize, PathBuf)]> = Arc::from(pending);
        let total = sources.len();
        let (tx, rx) = std::sync::mpsc::channel::<(usize, Option<PathBuf>)>();
        let next = Arc::new(AtomicUsize::new(0));
        for _ in 0..workers {
            ICON_WORKERS.fetch_add(1, Ordering::SeqCst);
            let tx = tx.clone();
            let next = next.clone();
            let sources = sources.clone();
            let spawned = std::thread::Builder::new()
                .name("kestrel-app-icon".into())
                .spawn(move || {
                    let _guard = IconWorkerGuard;
                    loop {
                        let index = next.fetch_add(1, Ordering::SeqCst);
                        let Some((slot, path)) = sources.get(index) else {
                            break;
                        };
                        let icon = resolve_windows_icon(path);
                        if tx.send((*slot, icon)).is_err() {
                            break;
                        }
                    }
                });
            if spawned.is_err() {
                ICON_WORKERS.fetch_sub(1, Ordering::SeqCst);
            }
        }
        drop(tx);
        let mut remaining = total;
        let deadline = Instant::now() + ICON_TIMEOUT;
        while remaining > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok((slot, icon)) => {
                    if let Some(existing) = icons.get_mut(slot) {
                        *existing = icon;
                        remaining -= 1;
                    }
                }
                Err(_) => break,
            }
        }
    }
    for (entry, icon) in entries.iter_mut().zip(icons) {
        entry.icon_path = icon;
    }
}

#[cfg(windows)]
fn windows_entry_for_path(path: &Path, ext: &str) -> Option<AppEntry> {
    let stem = path.file_stem().and_then(|stem| stem.to_str())?;
    let lower = stem.to_ascii_lowercase();
    if lower.contains("uninstall") || lower.contains("readme") {
        return None;
    }
    let name = stem.to_string();
    let launch = Some(LaunchSpec {
        program: path.to_string_lossy().into_owned(),
        args: Vec::new(),
        cwd: path.parent().map(Path::to_path_buf),
    });
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let parent_name = path
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let mut alias_lower = String::new();
    // Windows' shell search knows shortcuts by their target executable's
    // name as well as the localized shortcut label (for example a Chinese
    // `微信.lnk` pointing at `WeChat.exe` is found by typing `wechat`).
    // Extract target executable hints from the shortcut payload so our
    // index does the same.
    if ext == "lnk" {
        if fs::metadata(path)
            .ok()
            .is_some_and(|meta| meta.len() <= 1_048_576)
        {
            if let Ok(bytes) = fs::read(path) {
                for hint in extract_lnk_hints(&bytes) {
                    alias_lower.push(' ');
                    alias_lower.push_str(&hint);
                }
            }
        }
    } else if ext == "url"
        && fs::metadata(path)
            .ok()
            .is_some_and(|meta| meta.len() <= 1_048_576)
    {
        if let Ok(text) = fs::read_to_string(path) {
            for line in text.lines() {
                if let Some(url) = line.strip_prefix("URL=") {
                    alias_lower.push(' ');
                    alias_lower.push_str(url.trim());
                }
            }
        }
    }
    for alias in system_app_aliases(&lower, &name) {
        alias_lower.push(' ');
        alias_lower.push_str(alias);
    }
    let alias_lower = alias_lower.trim().to_lowercase();
    let keyword_lower = String::new();
    let description_lower = String::new();
    let path_lower = format!("{file_name} {parent_name}").trim().to_lowercase();
    let pinyin_lower = app_pinyin_lower(&format!("{name} {alias_lower}"));
    Some(AppEntry {
        id: format!("app:{}", path.display()),
        name_lower: name.to_ascii_lowercase(),
        alias_lower,
        keyword_lower,
        description_lower,
        path_lower,
        pinyin_lower,
        name,
        path: path.to_path_buf(),
        launch,
        keywords: String::new(),
        icon_path: None,
    })
}

#[cfg(windows)]
fn derive_windows_entries(dir: &Path, depth: u8, out: &mut Vec<AppEntry>, budget: &mut usize) {
    if depth == 0 || *budget == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        if *budget == 0 {
            break;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            derive_windows_entries(&path, depth - 1, out, budget);
            continue;
        }
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if !matches!(ext.as_str(), "lnk" | "url" | "exe") {
            continue;
        }
        if let Some(entry) = windows_entry_for_path(&path, &ext) {
            *budget = (*budget).saturating_sub(1);
            out.push(entry);
        }
    }
}

/// Scan the printable strings inside a Windows `.lnk` file for target
/// executable names. Shortcuts store paths in both UTF-16LE and ANSI forms, so
/// decoding both covers shortcuts created by different Windows versions
/// without depending on shell COM APIs at index time.
#[allow(dead_code)]
fn extract_lnk_hints(bytes: &[u8]) -> Vec<String> {
    let mut strings: Vec<String> = Vec::new();
    // UTF-16LE printable runs.
    let mut current: Vec<u8> = Vec::new();
    let mut index = 0;
    while index + 1 < bytes.len() {
        let low = bytes[index];
        let high = bytes[index + 1];
        if high == 0 && (0x20..0x7f).contains(&low) {
            current.push(low);
            index += 2;
        } else {
            if current.len() >= 4 {
                if let Ok(text) = String::from_utf8(current.clone()) {
                    strings.push(text);
                }
            }
            current.clear();
            index += 2;
        }
    }
    if current.len() >= 4 {
        if let Ok(text) = String::from_utf8(current) {
            strings.push(text);
        }
    }
    // Printable ASCII runs are also present in older shortcuts.
    let mut current: Vec<u8> = Vec::new();
    for &byte in bytes {
        if (0x20..0x7f).contains(&byte) {
            current.push(byte);
        } else {
            if current.len() >= 4 {
                if let Ok(text) = String::from_utf8(current.clone()) {
                    strings.push(text);
                }
            }
            current.clear();
        }
    }
    if current.len() >= 4 {
        if let Ok(text) = String::from_utf8(current) {
            strings.push(text);
        }
    }
    let mut hints: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for text in strings {
        for token in text.split(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\0') {
            let token = token.trim_matches(|ch: char| ch == ',' || ch == ';');
            if token.len() < 3 || token.len() > 260 {
                continue;
            }
            let lower = token.to_ascii_lowercase();
            let executable = [".exe", ".com", ".bat", ".cmd"]
                .iter()
                .any(|suffix| lower.ends_with(suffix));
            let value = if executable {
                let trimmed = token.replace('\\', "/");
                let file_name = trimmed.rsplit('/').next().unwrap_or(&trimmed);
                file_name
                    .rsplit_once('.')
                    .map(|(stem, _)| stem)
                    .unwrap_or(file_name)
                    .to_string()
            } else if let Some(before) = lower.split_once(".exe").map(|(before, _)| before) {
                let trimmed = before.replace('\\', "/");
                trimmed.rsplit('/').next().unwrap_or("").trim().to_string()
            } else {
                continue;
            };
            if value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == ' ' || ch == '_' || ch == '-')
                && value.chars().any(|ch| ch.is_alphabetic())
                && seen.insert(value.to_lowercase())
            {
                hints.push(value);
            }
        }
    }
    hints
}

#[cfg(windows)]
fn windows_icon_cache_path(source: &Path) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.to_string_lossy().to_lowercase().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    crate::platform::paths::cache_dir()
        .join("app-icons")
        .join(format!("{hash:016x}.png"))
}

/// Extract the shell icon of a shortcut or executable into a cached PNG so the
/// UI can show each application with its own icon.
#[cfg(windows)]
fn resolve_windows_icon(source: &Path) -> Option<PathBuf> {
    let destination = windows_icon_cache_path(source);
    if destination.is_file() {
        return Some(destination);
    }
    let bytes = extract_windows_icon_png(source)?;
    crate::util::atomic_write(&destination, &bytes).ok()?;
    Some(destination)
}

#[cfg(windows)]
fn extract_windows_icon_png(source: &Path) -> Option<Vec<u8>> {
    use std::mem::{size_of, zeroed};
    use std::ptr::null;

    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide: Vec<u16> = source
        .to_string_lossy()
        .replace('/', "\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // Shell icon lookup resolves shortcuts through COM; initialise it if the
    // calling thread has not done so already.
    let com = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let result = unsafe {
        let mut info: SHFILEINFOW = zeroed();
        let found = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if found == 0 || info.hIcon.is_null() {
            None
        } else {
            let png = icon_handle_to_png(info.hIcon);
            DestroyIcon(info.hIcon);
            png
        }
    };
    if com >= 0 {
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(windows)]
unsafe fn icon_handle_to_png(
    hicon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info: ICONINFO = zeroed();
    if GetIconInfo(hicon, &mut info) == 0 {
        return None;
    }
    let result = (|| {
        if info.hbmColor.is_null() {
            return None;
        }
        let mut bitmap: BITMAP = zeroed();
        if GetObjectW(
            info.hbmColor,
            size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut c_void,
        ) == 0
        {
            return None;
        }
        let width = bitmap.bmWidth;
        let height = bitmap.bmHeight;
        if !(1..=512).contains(&width) || !(1..=512).contains(&height) {
            return None;
        }
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return None;
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = GetDIBits(
            hdc,
            info.hbmColor,
            0,
            height as u32,
            pixels.as_mut_ptr() as *mut c_void,
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if lines == 0 {
            DeleteDC(hdc);
            return None;
        }
        let has_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
        let mask = if has_alpha {
            None
        } else {
            read_icon_mask(hdc, info.hbmMask, width, height)
        };
        DeleteDC(hdc);
        let mut rgba = vec![0u8; pixels.len()];
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            let alpha = if has_alpha {
                pixel[3]
            } else if mask
                .as_ref()
                .and_then(|mask| mask.get(index))
                .copied()
                .unwrap_or(1)
                == 0
            {
                255
            } else {
                0
            };
            rgba[index * 4] = pixel[2];
            rgba[index * 4 + 1] = pixel[1];
            rgba[index * 4 + 2] = pixel[0];
            rgba[index * 4 + 3] = alpha;
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba)?;
        let mut cursor = std::io::Cursor::new(Vec::new());
        image.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
        Some(cursor.into_inner())
    })();
    if !info.hbmColor.is_null() {
        DeleteObject(info.hbmColor);
    }
    if !info.hbmMask.is_null() {
        DeleteObject(info.hbmMask);
    }
    result
}

/// Read a 1-bit icon mask. Mask bits set to 1 mark transparent pixels.
#[cfg(windows)]
unsafe fn read_icon_mask(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hbm_mask: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    width: i32,
    height: i32,
) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Graphics::Gdi::{
        GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };

    if hbm_mask.is_null() {
        return None;
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 1;
    bmi.bmiHeader.biCompression = BI_RGB;
    let stride = (width as usize).div_ceil(32) * 4;
    let mut bits = vec![0u8; stride * height as usize];
    let lines = GetDIBits(
        hdc,
        hbm_mask,
        0,
        height as u32,
        bits.as_mut_ptr() as *mut c_void,
        &mut bmi,
        DIB_RGB_COLORS,
    );
    if lines == 0 {
        return None;
    }
    let mut mask = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height as usize {
        let row = &bits[y * stride..(y + 1) * stride];
        for x in 0..width as usize {
            let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
            mask.push(bit);
        }
    }
    Some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_parsing_handles_quotes_and_codes() {
        let tokens =
            parse_exec_line("env FOO=bar \"/opt/My App/run\" --name=\"Hi there\" %U --flag=%%");
        assert_eq!(
            tokens,
            vec!["/opt/My App/run", "--name=Hi there", "--flag=%"]
        );
        let tokens = parse_exec_line("firefox --new-window %u");
        assert_eq!(tokens, vec!["firefox", "--new-window"]);
    }

    #[test]
    fn desktop_entry_is_parsed() {
        let text = "[Desktop Entry]\nType=Application\nName=Example App\nExec=example --open %U\nKeywords=test;demo;\nNoDisplay=false\n";
        let entry = parse_desktop_entry(text, Path::new("/tmp/example.desktop")).unwrap();
        assert_eq!(entry.name, "Example App");
        let spec = entry.launch.unwrap();
        assert_eq!(spec.program, "example");
        assert_eq!(spec.args, vec!["--open"]);
        assert!(entry.keyword_lower.contains("demo"));
    }

    #[test]
    fn desktop_entry_path_sets_working_directory() {
        let dir = std::env::temp_dir().join(format!("kestrel-desktop-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Path Demo\nExec=demo --flag\nPath={}\n",
            dir.display()
        );
        let entry = parse_desktop_entry(&text, Path::new("/tmp/path-demo.desktop")).expect("parse");
        let spec = entry.launch.expect("desktop entry should launch");
        assert_eq!(spec.cwd.as_deref(), Some(dir.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_entry_missing_path_is_ignored() {
        let text = "[Desktop Entry]\nType=Application\nName=Missing Path\nExec=demo\nPath=/nonexistent/kestrel-test-dir\n";
        let entry = parse_desktop_entry(text, Path::new("/tmp/missing-path.desktop"))
            .expect("desktop entry should parse");
        let spec = entry.launch.expect("desktop entry should launch");
        assert!(spec.cwd.is_none());
    }

    #[test]
    fn common_system_apps_have_chinese_aliases_and_pinyin() {
        let calc = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Calculator\nExec=gnome-calculator\n",
            Path::new("/usr/share/applications/org.gnome.Calculator.desktop"),
        )
        .expect("calculator desktop entry should parse");
        assert!(calc.alias_lower.contains("计算器"));
        assert!(calc.pinyin_lower.contains("jsq"), "{}", calc.pinyin_lower);
        assert!(
            calc.pinyin_lower.contains("jisuanqi"),
            "{}",
            calc.pinyin_lower
        );
        let calendar = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Calendar\nExec=gnome-calendar\n",
            Path::new("/usr/share/applications/org.gnome.Calendar.desktop"),
        )
        .expect("calendar desktop entry should parse");
        assert!(calendar.alias_lower.contains("日历"));
        assert!(
            calendar.pinyin_lower.contains("rili"),
            "{}",
            calendar.pinyin_lower
        );
    }

    #[test]
    fn desktop_search_categories_are_separated() {
        let text = "[Desktop Entry]\nType=Application\nName=Demo App\n\
Keywords=alpha;beta;\nComment=Does gamma things\nExec=/opt/demo/bin/demobin\n";
        let entry = parse_desktop_entry(text, Path::new("/tmp/org.example.demo.desktop"))
            .expect("desktop entry should parse");
        assert_eq!(entry.name_lower, "demo app");
        assert!(entry.keyword_lower.contains("alpha"));
        assert!(entry.keyword_lower.contains("beta"));
        assert!(entry.description_lower.contains("gamma"));
        assert!(!entry.keyword_lower.contains("gamma"));
        assert!(!entry.alias_lower.contains("gamma"));
        assert!(entry.path_lower.contains("org.example.demo"));
        assert!(entry.path_lower.contains("demobin"));
        assert!(!entry.alias_lower.contains("org.example.demo"));
        assert!(!entry.keyword_lower.contains("org.example.demo"));
    }

    #[test]
    fn icon_size_parsing_handles_scaled_directories() {
        assert_eq!(
            icon_size_from_path(Path::new("/icons/Yaru/256x256/apps/a.png")),
            256
        );
        assert_eq!(
            icon_size_from_path(Path::new("/icons/Yaru/128x128@2/apps/a.png")),
            256
        );
        assert_eq!(
            icon_size_from_path(Path::new("/icons/Yaru/16x16@2x/apps/a.png")),
            32
        );
        assert_eq!(
            icon_size_from_path(Path::new("/icons/hicolor/scalable/apps/a.svg")),
            256
        );
        assert_eq!(
            strip_icon_extension("org.gnome.Terminal.svg"),
            "org.gnome.Terminal"
        );
    }

    #[test]
    fn hidden_entries_are_skipped() {
        let text = "[Desktop Entry]\nType=Application\nName=Hidden\nExec=hidden\nHidden=true\n";
        assert!(parse_desktop_entry(text, Path::new("/tmp/hidden.desktop")).is_none());
        let text = "[Desktop Entry]\nType=Link\nName=Link\nURL=https://example.com\n";
        assert!(parse_desktop_entry(text, Path::new("/tmp/link.desktop")).is_none());
    }

    #[test]
    fn icns_extracts_largest_preferred_png_chunk() {
        let small = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        let large = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9, 9, 9, 9, 9, 9,
        ];
        let mut chunks = Vec::new();
        for (tag, data) in [(b"ic07", &small[..]), (b"ic08", &large[..])] {
            chunks.extend_from_slice(tag);
            chunks.extend_from_slice(&((data.len() + 8) as u32).to_be_bytes());
            chunks.extend_from_slice(data);
        }
        let mut icns = Vec::new();
        icns.extend_from_slice(b"icns");
        icns.extend_from_slice(&((chunks.len() + 8) as u32).to_be_bytes());
        icns.extend_from_slice(&chunks);
        let extracted = extract_png_from_icns(&icns).unwrap();
        assert_eq!(extracted, large);
        assert!(extract_png_from_icns(b"not an icns file").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_extraction_produces_a_png() {
        let system_root = std::env::var_os("SystemRoot")
            .unwrap_or_else(|| std::ffi::OsString::from("C:\\Windows"));
        let candidates = [
            Path::new("System32").join("notepad.exe"),
            Path::new("System32").join("cmd.exe"),
            Path::new("explorer.exe").to_path_buf(),
        ];
        let source = candidates
            .into_iter()
            .map(|relative| PathBuf::from(&system_root).join(relative))
            .find(|path| path.is_file())
            .expect("a system executable should exist");
        let png = extract_windows_icon_png(&source).expect("icon extraction should succeed");
        let image = image::load_from_memory(&png)
            .expect("extracted bytes should be a valid image")
            .to_rgba8();
        assert!(image.width() >= 16 && image.height() >= 16);
        assert!(
            image.pixels().any(|pixel| pixel[3] != 0),
            "the icon should contain visible pixels"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_icon_cache_key_is_deterministic_and_case_insensitive() {
        let lower = windows_icon_cache_path(Path::new("C:\\ProgramData\\Demo.lnk"));
        let upper = windows_icon_cache_path(Path::new("c:\\programdata\\demo.LNK"));
        let other = windows_icon_cache_path(Path::new("C:\\ProgramData\\Other.lnk"));
        assert_eq!(lower, upper);
        assert_ne!(lower, other);
        assert!(lower.ends_with("app-icons") || lower.parent().unwrap().ends_with("app-icons"));
    }

    #[test]
    fn search_metadata_is_bounded() {
        let mut text = String::from(
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\nComment=Demo application\n",
        );
        for index in 0..40 {
            text.push_str(&format!(
                "Comment[zz_{index}]={}\n",
                "translated description ".repeat(20)
            ));
        }
        text.push_str(&format!(
            "Comment={}\n",
            "long default description ".repeat(200)
        ));
        let entry = parse_desktop_entry(&text, Path::new("/tmp/demo.desktop"))
            .expect("desktop entry should parse");
        assert!(
            entry.alias_lower.len() + entry.keyword_lower.len() + entry.description_lower.len()
                < 2048,
            "search metadata should stay bounded, got {} + {} + {} chars",
            entry.alias_lower.len(),
            entry.keyword_lower.len(),
            entry.description_lower.len()
        );
        assert!(entry.description_lower.contains("demo application"));
    }

    #[test]
    fn localized_desktop_names_and_exec_names_are_searchable() {
        let text = "[Desktop Entry]\nType=Application\nName=WeChat\nName[zh_CN]=微信\n\
GenericName=Chat\nExec=/opt/wechat/bin/wechat %U\nComment=Instant messaging\n";
        let entry = parse_desktop_entry(text, Path::new("/tmp/com.tencent.wechat.desktop"))
            .expect("desktop entry should parse");
        // The active locale decides which name becomes `name_lower`; both the
        // default English name and localized names must remain searchable
        // across name + alias fields regardless of the host locale.
        let names = format!("{} {}", entry.name_lower, entry.alias_lower);
        assert!(names.contains("wechat"));
        assert!(names.contains("微信"));
        assert!(entry.keyword_lower.contains("chat"));
        assert!(entry.description_lower.contains("messaging"));
        assert!(
            entry.pinyin_lower.contains("wx"),
            "pinyin initials missing: {}",
            entry.pinyin_lower
        );
        assert!(
            entry.pinyin_lower.contains("weixin"),
            "full pinyin missing: {}",
            entry.pinyin_lower
        );
        assert!(entry.name == "WeChat" || entry.name == "微信");
    }

    #[test]
    fn lnk_hints_include_target_executable_stem() {
        let path = r"C:\Program Files\Tencent\WeChat\WeChat.exe";
        let mut bytes = Vec::new();
        for unit in path.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.push(0);
        bytes.push(0);
        let hints = extract_lnk_hints(&bytes);
        assert!(
            hints.iter().any(|hint| hint.eq_ignore_ascii_case("WeChat")),
            "hints: {hints:?}"
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_portable_scan_finds_appimage_and_executables() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "kestrel-portable-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("nested")).unwrap();
        fs::write(dir.join("Demo.AppImage"), b"#!/bin/sh\n").unwrap();
        fs::write(dir.join("nested/tool"), b"#!/bin/sh\n").unwrap();
        fs::write(dir.join("libdemo.so"), b"not an app").unwrap();
        for path in [
            dir.join("Demo.AppImage"),
            dir.join("nested/tool"),
            dir.join("libdemo.so"),
        ] {
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).unwrap();
        }
        let mut entries = Vec::new();
        let mut budget = MAX_EXTRA_APP_ENTRIES;
        collect_linux_portable(&dir, 3, &mut entries, &mut budget);
        assert!(entries
            .iter()
            .any(|entry| entry.name == "Demo" && entry.keywords == "appimage"));
        assert!(entries.iter().any(|entry| entry.name == "tool"));
        assert!(!entries.iter().any(|entry| entry.name == "libdemo"));
        let demo = entries.iter().find(|entry| entry.name == "Demo").unwrap();
        let spec = demo.launch.as_ref().unwrap();
        assert_eq!(PathBuf::from(&spec.program), dir.join("Demo.AppImage"));
        assert_eq!(spec.cwd.as_deref(), Some(dir.as_path()));
        let _ = fs::remove_dir_all(&dir);
    }
}
