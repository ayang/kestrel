use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Action, LaunchSpec};
use crate::platform::open;

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub name_lower: String,
    /// Combined lowercase text used for fuzzy matching.
    pub search_lower: String,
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

/// Return the installed applications for the current platform.
pub fn scan_applications() -> Vec<AppEntry> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut entries = scan_linux_desktop_entries();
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
        let mut entries = scan_macos_applications();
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
        let mut entries = scan_windows_applications();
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

/// Parse one freedesktop desktop entry. Returns `None` for hidden, non-application
/// or malformed entries.
pub fn parse_desktop_entry(text: &str, path: &Path) -> Option<AppEntry> {
    let mut name: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut keywords = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut entry_type = "Application".to_string();
    let mut try_exec: Option<String> = None;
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
            _ => {}
        }
    }
    if no_display || hidden || entry_type != "Application" {
        return None;
    }
    let name = name?.trim().to_string();
    if name.is_empty() {
        return None;
    }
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
    let launch = if terminal {
        wrap_in_terminal(&program, &args)
    } else {
        Some(LaunchSpec {
            program,
            args: args.split_off(0),
            cwd: None,
        })
    };
    let mut search = format!(
        "{name} {}",
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("")
    );
    if !keywords.is_empty() {
        search.push(' ');
        search.push_str(&keywords);
    }
    let icon_path = icon.as_deref().and_then(resolve_icon_file);
    let id = format!("app:{}", path.display());
    Some(AppEntry {
        id,
        name_lower: name.to_lowercase(),
        search_lower: search.to_lowercase(),
        name,
        path: path.to_path_buf(),
        launch,
        keywords,
        icon_path,
    })
}

/// Resolve a freedesktop `Icon=` value to a PNG file. SVGs are skipped because
/// the renderer decodes PNG/JPEG directly.
fn resolve_icon_file(icon: &str) -> Option<PathBuf> {
    let icon = icon.trim();
    if icon.is_empty() {
        return None;
    }
    let direct = Path::new(icon);
    if direct.is_absolute() {
        let extension = direct
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        return (matches!(extension.as_str(), "png" | "jpg" | "jpeg") && direct.is_file())
            .then(|| direct.to_path_buf());
    }
    let mut icon_roots: Vec<PathBuf> = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        icon_roots.push(PathBuf::from(data_home));
    } else {
        icon_roots.push(crate::platform::paths::home_dir().join(".local/share"));
    }
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for dir in data_dirs.split(':').filter(|dir| !dir.is_empty()) {
        icon_roots.push(PathBuf::from(dir));
    }
    icon_roots.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    icon_roots.push(crate::platform::paths::home_dir().join(".local/share/flatpak/exports/share"));
    icon_roots.push(PathBuf::from("/var/lib/snapd/desktop"));
    let mut seen = HashSet::new();
    icon_roots.retain(|root| seen.insert(root.clone()));
    let sizes = ["64x64", "48x48", "128x128", "256x256", "32x32", "512x512"];
    for root in &icon_roots {
        for size in sizes {
            let candidate = root
                .join("icons/hicolor")
                .join(size)
                .join("apps")
                .join(format!("{icon}.png"));
            if candidate.is_file() {
                return Some(candidate);
            }
            let candidate = root.join("pixmaps").join(format!("{icon}.png"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn wrap_in_terminal(program: &str, args: &[String]) -> Option<LaunchSpec> {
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
            cwd: None,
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
        cwd: None,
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
fn scan_macos_applications() -> Vec<AppEntry> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
        crate::platform::paths::home_dir().join("Applications"),
    ];
    if let Ok(extra) = std::env::var("KESTREL_EXTRA_APP_DIRS") {
        roots.extend(
            extra
                .split(':')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        );
    }
    let mut entries = Vec::new();
    for root in roots {
        scan_macos_dir(&root, 2, &mut entries);
    }
    entries
}

#[cfg(target_os = "macos")]
fn scan_macos_dir(dir: &Path, depth: u8, out: &mut Vec<AppEntry>) {
    if depth == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let is_app = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
        if is_app {
            if let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) {
                let name = name.to_string();
                let search = format!("{name} {name}");
                let id = format!("app:{}", path.display());
                out.push(AppEntry {
                    id,
                    name_lower: name.to_lowercase(),
                    search_lower: search.to_lowercase(),
                    name,
                    path,
                    launch: None,
                    keywords: String::new(),
                    icon_path: None,
                });
            }
        } else {
            scan_macos_dir(&path, depth - 1, out);
        }
    }
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn scan_windows_applications() -> Vec<AppEntry> {
    let mut roots = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData") {
        roots.push(PathBuf::from(program_data).join("Microsoft/Windows/Start Menu/Programs"));
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(&app_data).join("Microsoft/Windows/Start Menu/Programs"));
        roots.push(
            PathBuf::from(&app_data)
                .join("Microsoft/Internet Explorer/Quick Launch/User Pinned/TaskBar"),
        );
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Microsoft/WindowsApps"));
    }
    let mut entries = Vec::new();
    for root in roots {
        derive_windows_entries(&root, 5, &mut entries);
    }
    // Many Start Menu entries are shortcuts with the same target/name. Keep the
    // first occurrence by lowercase name to avoid a noisy list.
    let mut seen = HashSet::new();
    entries.retain(|entry| seen.insert(entry.name_lower.clone()));
    entries
}

#[cfg(windows)]
fn derive_windows_entries(dir: &Path, depth: u8, out: &mut Vec<AppEntry>) {
    if depth == 0 {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            derive_windows_entries(&path, depth - 1, out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if !matches!(ext.as_str(), "lnk" | "url" | "exe") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let lower = stem.to_ascii_lowercase();
        if lower.contains("uninstall") || lower.contains("readme") {
            continue;
        }
        let name = stem.to_string();
        out.push(AppEntry {
            id: format!("app:{}", path.display()),
            name_lower: name.to_ascii_lowercase(),
            search_lower: name.to_ascii_lowercase(),
            name,
            path,
            launch: None,
            keywords: String::new(),
            icon_path: None,
        });
    }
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
        assert!(entry.search_lower.contains("demo"));
    }

    #[test]
    fn hidden_entries_are_skipped() {
        let text = "[Desktop Entry]\nType=Application\nName=Hidden\nExec=hidden\nHidden=true\n";
        assert!(parse_desktop_entry(text, Path::new("/tmp/hidden.desktop")).is_none());
        let text = "[Desktop Entry]\nType=Link\nName=Link\nURL=https://example.com\n";
        assert!(parse_desktop_entry(text, Path::new("/tmp/link.desktop")).is_none());
    }
}
