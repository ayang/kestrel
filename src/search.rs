//! Pure search composition for built-in features, applications and files.
//!
//! Extension matching and asynchronous scripting are orchestrated by the
//! application layer; this module turns the current indexes and query into a
//! ranked, render-ready list without touching the UI.

use crate::config::{Alias, Config, Favorite, ShortcutAction, Snippet};
use crate::extensions::model::percent_encode;
use crate::extensions::{ExtensionManager, ExtensionQuery, InputMode};
use crate::fileindex::{display_path, FileEntry, FileIndex, FileKindFilter};
use crate::fuzzy;
use crate::i18n::tr;
use crate::model::{Action, ItemKind, LaunchSpec, LauncherItem, SettingsTab, SystemCommand};
use crate::platform::apps::{self, AppEntry};
use crate::platform::clipboard::{ClipKind, ClipboardHistory};
use crate::usage::UsageStore;
use crate::util::{expand_tilde, human_age, truncate_chars};

pub const SETTINGS_KEYWORDS: [&str; 2] = ["settings", "preferences"];

#[derive(Clone, Debug, Default)]
pub struct CoreSearchResult {
    pub items: Vec<LauncherItem>,
    /// Short label for the result list header.
    pub section: String,
}

fn split_keyword<'a>(query: &'a str, keyword: &str) -> Option<&'a str> {
    if keyword.is_empty() {
        return None;
    }
    let query_trimmed = query.trim_start();
    let lower = query_trimmed.to_lowercase();
    if lower == keyword.to_lowercase() {
        return Some("");
    }
    if !lower.starts_with(&keyword.to_lowercase()) {
        return None;
    }
    let index = query_trimmed
        .char_indices()
        .nth(keyword.chars().count())
        .map(|(index, _)| index)
        .unwrap_or(query_trimmed.len());
    let rest = &query_trimmed[index..];
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

/// Like [`split_keyword`], but always requires whitespace after the keyword so
/// one- and two-letter prefixes do not hijack ordinary typing.
fn split_prefix_keyword<'a>(query: &'a str, keyword: &str) -> Option<&'a str> {
    if keyword.is_empty() {
        return None;
    }
    let query_trimmed = query.trim_start();
    let lower = query_trimmed.to_lowercase();
    if !lower.starts_with(&keyword.to_lowercase()) {
        return None;
    }
    let index = query_trimmed
        .char_indices()
        .nth(keyword.chars().count())
        .map(|(index, _)| index)?;
    let rest = &query_trimmed[index..];
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileSearchMode {
    Open,
    Find,
    Files,
    Media,
}

impl FileSearchMode {
    const ALL: [Self; 4] = [Self::Open, Self::Find, Self::Files, Self::Media];

    fn keyword(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Find => "find",
            Self::Files => "f",
            Self::Media => "fm",
        }
    }

    fn allows_exact(self) -> bool {
        matches!(self, Self::Open | Self::Find)
    }

    fn reveal(self) -> bool {
        matches!(self, Self::Find)
    }

    fn filter(self) -> FileKindFilter {
        match self {
            Self::Media => FileKindFilter::Media,
            _ => FileKindFilter::All,
        }
    }

    fn is_media(self) -> bool {
        matches!(self, Self::Media)
    }

    fn section_label(self) -> String {
        let label = if self.is_media() {
            tr("Media")
        } else {
            tr("Files")
        };
        format!("{} · {}", label, self.keyword())
    }
}

fn split_file_mode(query: &str, mode: FileSearchMode) -> Option<&str> {
    if mode.allows_exact() {
        split_keyword(query, mode.keyword())
    } else {
        split_prefix_keyword(query, mode.keyword())
    }
}

fn file_search_mode(query: &str) -> Option<(FileSearchMode, &str)> {
    FileSearchMode::ALL
        .into_iter()
        .find_map(|mode| split_file_mode(query, mode).map(|rest| (mode, rest)))
}

fn app_search_query(query: &str) -> Option<&str> {
    split_prefix_keyword(query, "a")
}

fn truncate_title(text: &str, max_chars: usize) -> String {
    truncate_chars(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        max_chars,
    )
}

/// File-side results computed separately when the UI wants to keep file
/// search off its event-loop thread.
#[derive(Clone, Debug)]
pub enum FileSearchOutcome {
    /// Ordinary file matches appended below applications/commands.
    Append(Vec<LauncherItem>),
    /// Explicit `open`/`find` query: the full result list is file-only.
    Exclusive(CoreSearchResult),
}

/// Compose built-in results for a query. Extension keywords should be checked
/// by the caller first.
pub fn core_search(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    files: &FileIndex,
    usage: &UsageStore,
    clipboard: &ClipboardHistory,
    snippets: &[Snippet],
) -> CoreSearchResult {
    compose_core_search(
        query,
        config,
        apps,
        Some(files),
        None,
        None,
        usage,
        clipboard,
        snippets,
    )
}

/// Like [`core_search`], but file matches are supplied by a background worker.
#[allow(clippy::too_many_arguments)]
pub fn core_search_with_files(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    file_items: &[LauncherItem],
    file_index_ready: bool,
    usage: &UsageStore,
    clipboard: &ClipboardHistory,
    snippets: &[Snippet],
) -> CoreSearchResult {
    compose_core_search(
        query,
        config,
        apps,
        None,
        Some((file_items, file_index_ready)),
        None,
        usage,
        clipboard,
        snippets,
    )
}

/// Like [`core_search_with_files`], with an extension match treated as the
/// highest-priority group while ordinary application and file matches remain
/// available below it.
#[allow(clippy::too_many_arguments)]
pub fn core_search_with_files_and_extension(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    file_items: &[LauncherItem],
    file_index_ready: bool,
    extension_priority: Option<CoreSearchResult>,
    usage: &UsageStore,
    clipboard: &ClipboardHistory,
    snippets: &[Snippet],
) -> CoreSearchResult {
    compose_core_search(
        query,
        config,
        apps,
        None,
        Some((file_items, file_index_ready)),
        extension_priority,
        usage,
        clipboard,
        snippets,
    )
}

/// Immediate placeholder while an explicit file query is being searched on the
/// background worker.
pub fn pending_file_search(query: &str) -> Option<CoreSearchResult> {
    let (mode, _rest) = file_search_mode(query)?;
    Some(CoreSearchResult {
        items: vec![info_item(
            "files:pending",
            if mode.is_media() {
                tr("Searching media files…")
            } else {
                tr("Searching files…")
            },
            tr("Results appear as soon as the background search finishes"),
        )],
        section: mode.section_label(),
    })
}

/// Compute the file portion of a search for a query. This is what the worker
/// thread calls; it never touches UI state.
pub fn search_files_for_query(
    query: &str,
    config: &Config,
    files: &FileIndex,
    usage: &UsageStore,
) -> FileSearchOutcome {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return FileSearchOutcome::Append(Vec::new());
    }
    if app_search_query(query).is_some() {
        return FileSearchOutcome::Append(Vec::new());
    }
    if let Some((mode, rest)) = file_search_mode(query) {
        return FileSearchOutcome::Exclusive(file_results(
            rest,
            mode,
            config,
            files,
            &mode.section_label(),
        ));
    }
    if !files.ready {
        return FileSearchOutcome::Append(Vec::new());
    }
    let query_lower = trimmed.to_lowercase();
    FileSearchOutcome::Append(normal_file_items(
        &query_lower,
        config,
        files,
        usage,
        config.max_results,
    ))
}

#[allow(clippy::too_many_arguments)]
fn compose_core_search(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    files: Option<&FileIndex>,
    precomputed_files: Option<(&[LauncherItem], bool)>,
    extension_priority: Option<CoreSearchResult>,
    usage: &UsageStore,
    clipboard: &ClipboardHistory,
    snippets: &[Snippet],
) -> CoreSearchResult {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return empty_query_results(config, apps, usage);
    }

    // Explicit command-line / terminal box.
    if let Some(command) = trimmed.strip_prefix('>') {
        let command = command.trim();
        if command.is_empty() {
            let item = LauncherItem::new(
                "shell:terminal",
                tr("Open terminal"),
                tr("Press Enter to open a terminal"),
                ItemKind::Command,
                Action::RunShell(String::new()),
            )
            .with_badge("TERM");
            return CoreSearchResult {
                items: vec![item],
                section: tr("Terminal").into(),
            };
        }
        let item = LauncherItem::new(
            "shell:command",
            tr("Run in terminal: {}").replacen("{}", &truncate_title(command, 64), 1),
            tr("Press Enter to open a terminal and run this command"),
            ItemKind::Command,
            Action::RunShell(command.to_string()),
        )
        .with_badge("TERM")
        .with_copy_text(command.to_string());
        return CoreSearchResult {
            items: vec![item],
            section: tr("Terminal").into(),
        };
    }

    // File search keywords: open/find (files) and f/fm (files/media).
    if let Some((mode, rest)) = file_search_mode(query) {
        return match files {
            Some(files) => file_results(rest, mode, config, files, &mode.section_label()),
            None => pending_file_search(query).unwrap_or_else(|| CoreSearchResult {
                items: Vec::new(),
                section: mode.section_label(),
            }),
        };
    }

    // Application-only search with the `a ` prefix.
    if let Some(rest) = app_search_query(query) {
        return app_results(rest, config, apps, usage);
    }

    let query_lower = trimmed.to_lowercase();
    let (normal_files, file_index_ready) = match precomputed_files {
        Some((items, ready)) => (items.to_vec(), ready),
        None => match files {
            Some(files) if files.ready => (
                normal_file_items(&query_lower, config, files, usage, config.max_results),
                true,
            ),
            _ => (Vec::new(), false),
        },
    };

    // Keyword features and extension commands are priorities, not exclusive
    // modes: the top group stays first while ordinary application and file
    // matches remain available below it.
    let keyword_priority = keyword_feature_results(trimmed, config, apps, clipboard, snippets);
    let priority = match (extension_priority, keyword_priority) {
        (Some(mut extension), Some(keyword)) => {
            let mut seen_ids: std::collections::HashSet<String> = extension
                .items
                .iter()
                .filter(|item| !item.id.is_empty())
                .map(|item| item.id.clone())
                .collect();
            let mut seen_actions: std::collections::HashSet<String> = extension
                .items
                .iter()
                .filter_map(|item| action_identity(&item.action))
                .collect();
            for item in keyword.items {
                if !item.id.is_empty() && !seen_ids.insert(item.id.clone()) {
                    continue;
                }
                if let Some(identity) = action_identity(&item.action) {
                    if !seen_actions.insert(identity) {
                        continue;
                    }
                }
                extension.items.push(item);
            }
            Some(extension)
        }
        (Some(extension), None) => Some(extension),
        (None, keyword) => keyword,
    };

    if let Some(priority) = priority {
        let normal = normal_results(
            trimmed,
            config,
            apps,
            &normal_files,
            file_index_ready,
            usage,
        );
        let mut items = priority.items;
        let mut seen_ids: std::collections::HashSet<String> = items
            .iter()
            .filter(|item| !item.id.is_empty())
            .map(|item| item.id.clone())
            .collect();
        let mut seen_actions: std::collections::HashSet<String> = items
            .iter()
            .filter_map(|item| action_identity(&item.action))
            .collect();
        for item in normal.items {
            if !item.id.is_empty() && !seen_ids.insert(item.id.clone()) {
                continue;
            }
            if let Some(identity) = action_identity(&item.action) {
                if !seen_actions.insert(identity) {
                    continue;
                }
            }
            items.push(item);
            if items.len() >= config.max_results {
                break;
            }
        }
        return CoreSearchResult {
            items,
            section: priority.section,
        };
    }

    normal_results(
        trimmed,
        config,
        apps,
        &normal_files,
        file_index_ready,
        usage,
    )
}

/// Precedence-ordered built-in keyword features. Only the first matching
/// feature contributes its priority rows; normal matches are appended later.
fn keyword_feature_results(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    clipboard: &ClipboardHistory,
    snippets: &[Snippet],
) -> Option<CoreSearchResult> {
    // Clipboard history.
    let clipboard_keywords = config.clipboard_keywords();
    if let Some(rest) = clipboard_keywords
        .iter()
        .find_map(|keyword| split_keyword(query, keyword))
    {
        return Some(clipboard_results(rest, config, clipboard));
    }

    // Snippets.
    if let Some(rest) = split_keyword(query, &config.snippet_keyword) {
        return Some(snippet_results(rest, snippets));
    }

    // Settings.
    if SETTINGS_KEYWORDS
        .iter()
        .any(|keyword| query.eq_ignore_ascii_case(keyword))
    {
        return Some(CoreSearchResult {
            items: settings_items(),
            section: tr("Settings").into(),
        });
    }

    // Built-in commands.
    if let Some(result) = builtin_command(query) {
        return Some(result);
    }

    // User-defined keyword aliases.
    if let Some(result) = alias_search(query, config, apps) {
        return Some(result);
    }

    None
}

/// Stable target identity used to avoid listing the same target twice when a
/// keyword feature and a normal result point at the same application or file.
fn action_identity(action: &Action) -> Option<String> {
    match action {
        Action::Launch(spec) => Some(format!(
            "launch:{}:{}:{}",
            spec.program,
            spec.args.join("\u{1f}"),
            spec.cwd
                .as_ref()
                .map(|cwd| cwd.display().to_string())
                .unwrap_or_default()
        )),
        Action::OpenPath(path) => Some(format!("open-path:{}", path.display())),
        Action::Reveal(path) => Some(format!("reveal:{}", path.display())),
        Action::OpenUrl(url) => Some(format!("open-url:{url}")),
        Action::CopyText(text) => Some(format!("copy-text:{text}")),
        Action::RunShell(command) => Some(format!("shell:{command}")),
        Action::ExtensionCommand {
            extension_id,
            command_id,
            args,
            ..
        } => Some(format!("extension:{extension_id}:{command_id}:{args}")),
        _ => None,
    }
}

fn info_item(id: &str, title: impl Into<String>, subtitle: impl Into<String>) -> LauncherItem {
    let mut item = LauncherItem::new(id, title, subtitle, ItemKind::Info, Action::None);
    item.valid = false;
    item
}

fn settings_items() -> Vec<LauncherItem> {
    SettingsTab::ALL
        .iter()
        .map(|tab| {
            let mut item = LauncherItem::new(
                format!("settings:{:?}", tab),
                format!("{} · {}", tr("Settings"), tab.label()),
                tr("Open Kestrel settings"),
                ItemKind::Setting,
                Action::Settings(Some(*tab)),
            )
            .with_badge("SETTINGS");
            item.copy_text = None;
            item
        })
        .collect()
}

fn system_command_item(command: SystemCommand) -> LauncherItem {
    let mut item = LauncherItem::new(
        format!("system:{:?}", command),
        command.title(),
        command.subtitle(),
        ItemKind::Command,
        Action::System(command),
    )
    .with_badge("SYSTEM");
    item.score = 100.0;
    item
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuiltinCommand {
    LockScreen,
    Sleep,
    EmptyTrash,
    Reload,
    Reindex,
    Quit,
}

impl BuiltinCommand {
    const ALL: [BuiltinCommand; 6] = [
        BuiltinCommand::LockScreen,
        BuiltinCommand::Sleep,
        BuiltinCommand::EmptyTrash,
        BuiltinCommand::Reload,
        BuiltinCommand::Reindex,
        BuiltinCommand::Quit,
    ];

    /// Exact keywords keep the single-command shortcut behaviour.
    fn exact_keywords(self) -> &'static [&'static str] {
        match self {
            Self::LockScreen => &["lock"],
            Self::Sleep => &["sleep"],
            Self::EmptyTrash => &["emptytrash", "empty trash"],
            Self::Reload => &["reload"],
            Self::Reindex => &["reindex"],
            Self::Quit => &["quit", "exit"],
        }
    }

    /// Broader keywords used when system commands are matched alongside apps
    /// and files.
    fn search_keywords(self) -> &'static [&'static str] {
        match self {
            Self::LockScreen => &["lock screen", "lockscreen", "lock workstation", "lock"],
            Self::Sleep => &["sleep mode", "sleep", "suspend"],
            Self::EmptyTrash => &[
                "empty trash",
                "emptytrash",
                "clear trash",
                "recycle bin",
                "trash",
            ],
            Self::Reload => &["reload extensions", "reload", "refresh"],
            Self::Reindex => &["rebuild index", "reindex", "index files"],
            Self::Quit => &["quit kestrel", "quit", "exit"],
        }
    }

    fn item(self) -> LauncherItem {
        match self {
            Self::LockScreen => system_command_item(SystemCommand::LockScreen),
            Self::Sleep => system_command_item(SystemCommand::Sleep),
            Self::EmptyTrash => system_command_item(SystemCommand::EmptyTrash),
            Self::Reload => LauncherItem::new(
                "command:reload",
                tr("Reload extensions and applications"),
                tr("Re-read extensions, the application index, and configuration"),
                ItemKind::Command,
                Action::ReloadExtensions,
            )
            .with_badge("COMMAND"),
            Self::Reindex => LauncherItem::new(
                "command:reindex",
                tr("Rebuild the file index"),
                tr("Rescan your configured file search roots"),
                ItemKind::Command,
                Action::ReindexFiles,
            )
            .with_badge("COMMAND"),
            Self::Quit => LauncherItem::new(
                "command:quit",
                tr("Quit Kestrel"),
                tr("Stop the launcher and its background helpers"),
                ItemKind::Command,
                Action::Quit,
            )
            .with_badge("COMMAND"),
        }
    }
}

fn builtin_command(query: &str) -> Option<CoreSearchResult> {
    let lower = query.trim().to_lowercase();
    let command = BuiltinCommand::ALL
        .into_iter()
        .find(|command| command.exact_keywords().contains(&lower.as_str()))?;
    Some(CoreSearchResult {
        items: vec![command.item()],
        section: tr("Commands").into(),
    })
}

/// System commands that loosely match a normal query. They are ranked above
/// applications and files so typing e.g. `trash` or `lock s` finds them first.
fn builtin_command_hits(query_lower: &str) -> Vec<LauncherItem> {
    if query_lower.chars().count() < 3 {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for command in BuiltinCommand::ALL {
        let mut best: Option<f32> = None;
        for keyword in command.search_keywords() {
            let matched = keyword.starts_with(query_lower) || keyword.contains(query_lower);
            if !matched {
                continue;
            }
            if let Some(score) = fuzzy::score_terms(query_lower, keyword) {
                best = Some(best.map_or(score, |current: f32| current.max(score)));
            }
        }
        if let Some(score) = best {
            let mut item = command.item();
            item.score = score;
            hits.push(item);
        }
    }
    hits
}

fn empty_query_results(config: &Config, apps: &[AppEntry], usage: &UsageStore) -> CoreSearchResult {
    let favorites = favorite_items(config, apps);
    let has_favorites = !favorites.is_empty();
    let favorite_ids: std::collections::HashSet<String> =
        favorites.iter().map(|item| item.id.clone()).collect();
    let mut ranked: Vec<&AppEntry> = apps.iter().collect();
    if config.usage_ranking {
        ranked.sort_by(|a, b| {
            usage
                .usage_order(&b.id)
                .cmp(&usage.usage_order(&a.id))
                .then_with(|| a.name_lower.cmp(&b.name_lower))
        });
    } else {
        ranked.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    }
    ranked.truncate(10);
    let mut items: Vec<LauncherItem> = favorites;
    items.extend(
        ranked
            .into_iter()
            .filter(|app| !favorite_ids.contains(&app.id))
            .map(|app| app_item(app, config, usage, 1.0)),
    );
    if items.is_empty() {
        items.push(info_item(
            "empty:apps",
            tr("No applications indexed yet"),
            tr("Use Settings › General to refresh, or check that desktop entries are installed"),
        ));
    }
    items.push(
        LauncherItem::new(
            "settings:quick",
            tr("Kestrel Settings"),
            tr("Hotkey, appearance, files, clipboard and plugins"),
            ItemKind::Setting,
            Action::Settings(None),
        )
        .with_badge("SETTINGS"),
    );
    CoreSearchResult {
        items,
        section: if has_favorites {
            tr("Favorites & Applications").into()
        } else if config.usage_ranking && usage.entries.is_empty() {
            tr("Quick Launch").into()
        } else {
            tr("Applications").into()
        },
    }
}

fn expand_shortcut_text(text: &str, query: &str) -> String {
    text.replace("{query}", query)
}

/// Resolve a saved shortcut target into a concrete launcher action.
fn resolve_shortcut(
    shortcut: &ShortcutAction,
    query: &str,
    apps: &[AppEntry],
) -> Option<(Action, Option<std::path::PathBuf>)> {
    match shortcut {
        ShortcutAction::App { name } => {
            let name = name.trim();
            let lower = name.to_lowercase();
            let app = apps
                .iter()
                .find(|app| app.name_lower == lower || app.id == name)
                .or_else(|| apps.iter().find(|app| app.name_lower.contains(&lower)))?;
            Some((app.action(), app.icon_path.clone()))
        }
        ShortcutAction::Path { path } => {
            let expanded = expand_tilde(&expand_shortcut_text(path, query));
            Some((Action::OpenPath(expanded), None))
        }
        ShortcutAction::Url { url } => {
            let url = url.replace("{query}", &percent_encode(query));
            if url.trim().is_empty() {
                None
            } else {
                Some((Action::OpenUrl(url), None))
            }
        }
        ShortcutAction::Copy { text } => {
            Some((Action::CopyText(expand_shortcut_text(text, query)), None))
        }
        ShortcutAction::Shell { command } => {
            Some((Action::RunShell(expand_shortcut_text(command, query)), None))
        }
        ShortcutAction::Launch { program, args, cwd } => {
            let program = expand_shortcut_text(program, query);
            if program.trim().is_empty() {
                return None;
            }
            let args = args
                .iter()
                .map(|arg| expand_shortcut_text(arg, query))
                .collect();
            let cwd = cwd
                .as_deref()
                .map(|cwd| expand_tilde(&expand_shortcut_text(cwd, query)));
            Some((Action::Launch(LaunchSpec { program, args, cwd }), None))
        }
        ShortcutAction::Extension {
            extension_id,
            command_id,
            args,
            keyword,
        } => {
            let args = if args.contains("{query}") {
                expand_shortcut_text(args, query)
            } else if !query.is_empty() {
                query.to_string()
            } else {
                args.clone()
            };
            Some((
                Action::ExtensionCommand {
                    extension_id: extension_id.clone(),
                    command_id: command_id.clone(),
                    args,
                    keyword: keyword.clone(),
                },
                None,
            ))
        }
    }
}

fn shortcut_kind(action: &Action) -> ItemKind {
    match action {
        Action::CopyText(_) => ItemKind::Snippet,
        Action::RunShell(_) => ItemKind::Command,
        Action::ExtensionCommand { .. } => ItemKind::Extension,
        Action::OpenUrl(_) => ItemKind::WebSearch,
        _ => ItemKind::Application,
    }
}

fn alias_item(alias: &Alias, rest: &str, apps: &[AppEntry]) -> Option<LauncherItem> {
    let (action, icon) = resolve_shortcut(&alias.action, rest, apps)?;
    let kind = shortcut_kind(&action);
    let subtitle = if rest.is_empty() {
        format!("{} · {}", tr("Alias"), alias.keyword)
    } else {
        format!(
            "{} · {} · {}",
            tr("Alias"),
            alias.keyword,
            truncate_title(rest, 56)
        )
    };
    let mut item = LauncherItem::new(
        format!("alias:{}", alias.keyword),
        alias.name.clone(),
        subtitle,
        kind,
        action,
    )
    .with_badge("ALIAS");
    item.icon_path = icon;
    item.score = 100.0;
    Some(item)
}

fn alias_search(query: &str, config: &Config, apps: &[AppEntry]) -> Option<CoreSearchResult> {
    for alias in &config.aliases {
        let Some(rest) = split_keyword(query, &alias.keyword) else {
            continue;
        };
        if let Some(item) = alias_item(alias, rest, apps) {
            return Some(CoreSearchResult {
                items: vec![item],
                section: format!("{} · {}", tr("Alias"), alias.name),
            });
        }
    }
    None
}

fn favorite_item(favorite: &Favorite, apps: &[AppEntry], score: f32) -> Option<LauncherItem> {
    let (action, icon) = resolve_shortcut(&favorite.action, "", apps)?;
    let kind = shortcut_kind(&action);
    let subtitle = if favorite.subtitle.is_empty() {
        tr("Pinned favorite").to_string()
    } else {
        favorite.subtitle.clone()
    };
    let mut item = LauncherItem::new(
        if favorite.id.is_empty() {
            format!("favorite:{}", favorite.title.to_lowercase())
        } else {
            favorite.id.clone()
        },
        favorite.title.clone(),
        subtitle,
        kind,
        action,
    )
    .with_badge("PIN");
    item.icon_path = icon;
    item.score = score;
    Some(item)
}

fn favorite_items(config: &Config, apps: &[AppEntry]) -> Vec<LauncherItem> {
    config
        .favorites
        .iter()
        .filter_map(|favorite| favorite_item(favorite, apps, 1000.0))
        .collect()
}

fn app_item(app: &AppEntry, config: &Config, usage: &UsageStore, base_score: f32) -> LauncherItem {
    let mut item = LauncherItem::new(
        app.id.clone(),
        app.name.clone(),
        display_path(&app.path),
        ItemKind::Application,
        app.action(),
    )
    .with_badge("APP")
    .with_path(app.path.clone())
    .with_copy_text(app.path.display().to_string());
    item.score = base_score
        + if config.usage_ranking {
            usage.boost(&app.id)
        } else {
            0.0
        };
    if let Some(icon) = app.icon() {
        item.icon_path = Some(icon.to_path_buf());
    }
    item
}

const TIER_CALCULATION: u8 = 0;
const TIER_COMMAND: u8 = 1;
const TIER_FAVORITE: u8 = 2;
const TIER_NORMAL: u8 = 3;

/// Applications and files share one relevance ranking; applications get a
/// meaningful additive preference so a relevant app beats a similarly named
/// file without letting path/description coincidences win.
const APP_KIND_PREFERENCE: f32 = 1.8;
/// App display-name matches are the strongest signal.
const APP_NAME_WEIGHT: f32 = 1.15;
/// Alternate display names (localized names, default English names) are the
/// next strongest signal.
const APP_ALIAS_WEIGHT: f32 = 1.05;
/// Explicit keywords and generic category names (`Keywords`, `GenericName`).
const APP_KEYWORD_WEIGHT: f32 = 0.9;
/// Pinyin initials are the primary way to find Chinese app names by keyboard.
const APP_PINYIN_WEIGHT: f32 = 1.05;
/// Comments/descriptions are weaker evidence than names or keywords.
const APP_DESCRIPTION_WEIGHT: f32 = 0.4;
/// Path-derived text (desktop file id, executable stem, parent folder) must
/// stay low so path coincidences do not outrank matching file names.
const APP_PATH_WEIGHT: f32 = 0.2;

/// Score a query term against individual whitespace-separated metadata tokens.
/// Matching inside a token keeps contiguous keywords strong while preventing
/// unrelated translated words or description words from chaining into an
/// accidental subsequence match.
fn best_token_score(
    scratch: &mut fuzzy::Scratch,
    query_term: &str,
    haystack_lower: &str,
) -> Option<f32> {
    let mut best: Option<f32> = None;
    for token in haystack_lower.split_whitespace() {
        if token.len() < query_term.len() {
            continue;
        }
        let Some(score) = scratch.score_terms(query_term, token) else {
            continue;
        };
        best = Some(best.map_or(score, |current: f32| current.max(score)));
    }
    best
}

fn score_metadata_terms(
    scratch: &mut fuzzy::Scratch,
    query_lower: &str,
    haystack_lower: &str,
) -> Option<f32> {
    let mut terms = query_lower.split_whitespace();
    let first = terms.next()?;
    let mut total = best_token_score(scratch, first, haystack_lower)?;
    for term in terms {
        total += best_token_score(scratch, term, haystack_lower)?;
    }
    Some(total)
}

fn rank_app_hits<'a>(query_lower: &str, apps: &'a [AppEntry]) -> Vec<(f32, &'a AppEntry)> {
    let mut fuzzy_scratch = fuzzy::Scratch::default();
    let strong_floor = fuzzy::strong_minimum_score(query_lower);
    // Metadata (comments, path-derived names) is noisier than the display
    // name or explicit aliases, so require a clearly contiguous match.
    let metadata_floor = strong_floor * 1.25;
    let mut app_hits: Vec<(f32, &AppEntry)> = Vec::new();
    for app in apps {
        let name_score = fuzzy_scratch
            .score_terms(query_lower, &app.name_lower)
            .filter(|score| *score >= strong_floor)
            .map(|score| score * APP_NAME_WEIGHT);
        let alias_score = score_metadata_terms(&mut fuzzy_scratch, query_lower, &app.alias_lower)
            .filter(|score| *score >= strong_floor)
            .map(|score| score * APP_ALIAS_WEIGHT);
        let keyword_score =
            score_metadata_terms(&mut fuzzy_scratch, query_lower, &app.keyword_lower)
                .filter(|score| *score >= strong_floor)
                .map(|score| score * APP_KEYWORD_WEIGHT);
        let pinyin_score = if query_lower.is_ascii() && !app.pinyin_lower.is_empty() {
            score_metadata_terms(&mut fuzzy_scratch, query_lower, &app.pinyin_lower)
                .filter(|score| *score >= strong_floor)
                .map(|score| score * APP_PINYIN_WEIGHT)
        } else {
            None
        };
        let description_score =
            score_metadata_terms(&mut fuzzy_scratch, query_lower, &app.description_lower)
                .filter(|score| *score >= metadata_floor)
                .map(|score| score * APP_DESCRIPTION_WEIGHT);
        let path_score = score_metadata_terms(&mut fuzzy_scratch, query_lower, &app.path_lower)
            .filter(|score| *score >= metadata_floor)
            .map(|score| score * APP_PATH_WEIGHT);
        let Some(score) = [
            name_score,
            alias_score,
            keyword_score,
            pinyin_score,
            description_score,
            path_score,
        ]
        .into_iter()
        .flatten()
        .reduce(f32::max) else {
            continue;
        };
        app_hits.push((score, app));
    }
    app_hits.sort_by(|(score_a, app_a), (score_b, app_b)| {
        score_b
            .partial_cmp(score_a)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| app_a.name_lower.cmp(&app_b.name_lower))
    });
    app_hits
}

fn app_results(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    usage: &UsageStore,
) -> CoreSearchResult {
    let query = query.trim();
    let mut items: Vec<LauncherItem> = if query.is_empty() {
        let mut ranked: Vec<&AppEntry> = apps.iter().collect();
        if config.usage_ranking {
            ranked.sort_by(|a, b| {
                usage
                    .usage_order(&b.id)
                    .cmp(&usage.usage_order(&a.id))
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            });
        } else {
            ranked.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
        }
        ranked
            .into_iter()
            .take(config.max_results)
            .map(|app| app_item(app, config, usage, 1.0 + APP_KIND_PREFERENCE))
            .collect()
    } else {
        let query_lower = query.to_lowercase();
        rank_app_hits(&query_lower, apps)
            .into_iter()
            .take(config.max_results)
            .map(|(score, app)| app_item(app, config, usage, score + APP_KIND_PREFERENCE))
            .collect()
    };
    if items.is_empty() {
        items.push(if apps.is_empty() {
            info_item(
                "empty:apps",
                tr("No applications indexed yet"),
                tr("Use Settings › General to refresh, or check that desktop entries are installed"),
            )
        } else {
            info_item(
                "apps:empty",
                tr("No matching applications"),
                tr("Try another app name, alias or pinyin"),
            )
        });
    }
    CoreSearchResult {
        items,
        section: format!("{} · a", tr("Applications")),
    }
}

fn normal_results(
    query: &str,
    config: &Config,
    apps: &[AppEntry],
    file_items: &[LauncherItem],
    file_index_ready: bool,
    usage: &UsageStore,
) -> CoreSearchResult {
    let query_lower = query.to_lowercase();
    // Results are grouped by kind priority first (calculator, system commands,
    // applications, files) and ranked by relevance inside each group.
    let mut ranked: Vec<(u8, LauncherItem)> = Vec::new();

    // Calculator result takes the top spot.
    if let Some(calc) = crate::calculator::evaluate_query(query) {
        let copy_value = calc.answer.replace(',', "");
        let mut item = LauncherItem::new(
            format!("calc:{}", calc.expression),
            format!("= {}", calc.answer),
            format!("{} · {}", tr("Calculator"), calc.expression),
            ItemKind::Calculation,
            Action::CopyText(copy_value.clone()),
        )
        .with_badge("CALC")
        .with_copy_text(copy_value);
        item.score = 10_000.0;
        ranked.push((TIER_CALCULATION, item));
    }

    // System commands (lock, sleep, empty trash, reload, reindex, quit).
    for item in builtin_command_hits(&query_lower) {
        ranked.push((TIER_COMMAND, item));
    }

    let mut fuzzy_scratch = fuzzy::Scratch::default();
    // Pinned favorites appear with normal results when their title matches.
    for favorite in &config.favorites {
        let haystack = format!("{} {}", favorite.title, favorite.subtitle).to_lowercase();
        let Some(score) = fuzzy_scratch.score_terms(&query_lower, &haystack) else {
            continue;
        };
        if let Some(mut item) = favorite_item(favorite, apps, score + 1.5) {
            item.score = score + 1.5;
            ranked.push((TIER_FAVORITE, item));
        }
    }

    // Applications.
    for (score, app) in rank_app_hits(&query_lower, apps).into_iter().take(30) {
        let item = app_item(app, config, usage, score + APP_KIND_PREFERENCE);
        ranked.push((TIER_NORMAL, item));
    }

    // Files, already searched/scored by the index (possibly on a worker).
    for item in file_items {
        ranked.push((TIER_NORMAL, item.clone()));
    }

    ranked.sort_by(|(tier_a, a), (tier_b, b)| {
        tier_a.cmp(tier_b).then_with(|| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let mut seen_ids = std::collections::HashSet::new();
    ranked.retain(|(_, item)| item.id.is_empty() || seen_ids.insert(item.id.clone()));
    ranked.truncate(config.max_results);
    let items: Vec<LauncherItem> = ranked.into_iter().map(|(_, item)| item).collect();

    CoreSearchResult {
        items,
        section: if file_index_ready {
            tr("Applications & Files").into()
        } else {
            tr("Applications").into()
        },
    }
}

/// Build an application-styled item when a file-index entry is a portable app
/// (Linux `.AppImage`, Windows `.exe`, macOS `.app`).
fn file_app_item(entry: &FileEntry, score: f32) -> Option<LauncherItem> {
    let app = apps::file_app_entry(&entry.path, entry.is_dir)?;
    let mut item = LauncherItem::new(
        app.id.clone(),
        app.name.clone(),
        display_path(&app.path),
        ItemKind::Application,
        app.action(),
    )
    .with_badge("APP")
    .with_path(app.path.clone())
    .with_copy_text(app.path.display().to_string());
    item.score = score;
    if let Some(icon) = app.icon() {
        item.icon_path = Some(icon.to_path_buf());
    }
    Some(item)
}

fn normal_file_items(
    query_lower: &str,
    config: &Config,
    files: &FileIndex,
    usage: &UsageStore,
    limit: usize,
) -> Vec<LauncherItem> {
    files
        .search(query_lower, limit)
        .into_iter()
        .map(|(score, entry)| {
            if let Some(mut item) = file_app_item(entry, score) {
                if config.usage_ranking {
                    item.score += usage.boost(&item.id);
                }
                return item;
            }
            let id = format!("file:{}", entry.path.display());
            let title = entry
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&entry.path.to_string_lossy())
                .to_string();
            let kind = if entry.is_dir {
                ItemKind::Folder
            } else {
                ItemKind::File
            };
            let mut item = LauncherItem::new(
                id,
                title,
                display_path(&entry.path),
                kind,
                Action::OpenPath(entry.path.clone()),
            )
            .with_path(entry.path.clone())
            .with_copy_text(entry.path.display().to_string());
            item.score = score;
            if config.usage_ranking {
                item.score += usage.boost(&item.id);
            }
            item
        })
        .collect()
}

fn file_results(
    query: &str,
    mode: FileSearchMode,
    config: &Config,
    files: &FileIndex,
    section: &str,
) -> CoreSearchResult {
    let query = query.trim();
    if query.is_empty() {
        return CoreSearchResult {
            items: vec![info_item(
                "files:empty",
                if mode.reveal() {
                    tr("Find a file or folder")
                } else if mode.is_media() {
                    tr("Open a media file")
                } else {
                    tr("Open a file or folder")
                },
                tr("Type a name after the keyword"),
            )],
            section: section.into(),
        };
    }
    if !config.file_index_enabled {
        let mut item = info_item(
            "files:disabled",
            tr("File indexing is disabled"),
            tr("Enable it in Settings › Files to search files by name"),
        );
        item.action = Action::Settings(Some(SettingsTab::Files));
        item.valid = true;
        return CoreSearchResult {
            items: vec![item],
            section: section.into(),
        };
    }
    if !files.ready {
        return CoreSearchResult {
            items: vec![info_item(
                "files:indexing",
                tr("Still indexing files…"),
                tr("Results will appear here as soon as the background scan finishes"),
            )],
            section: section.into(),
        };
    }
    let query_lower = query.to_lowercase();
    let mut items = Vec::new();
    for (score, entry) in files.search_filtered(&query_lower, config.max_results, mode.filter()) {
        if !mode.reveal() && !mode.is_media() {
            if let Some(item) = file_app_item(entry, score) {
                items.push(item);
                continue;
            }
        }
        let title = entry
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_string();
        let action = if mode.reveal() {
            Action::Reveal(entry.path.clone())
        } else {
            Action::OpenPath(entry.path.clone())
        };
        let mut item = LauncherItem::new(
            format!("file:{}", entry.path.display()),
            title,
            display_path(&entry.path),
            if entry.is_dir {
                ItemKind::Folder
            } else {
                ItemKind::File
            },
            action,
        )
        .with_path(entry.path.clone())
        .with_copy_text(entry.path.display().to_string());
        item.score = score;
        items.push(item);
    }
    CoreSearchResult {
        items,
        section: section.into(),
    }
}

fn clipboard_results(
    query: &str,
    config: &Config,
    clipboard: &ClipboardHistory,
) -> CoreSearchResult {
    let query = query.trim();
    let mut items = Vec::new();
    let query_lower = query.to_lowercase();
    for (index, clip) in clipboard.items.iter().enumerate() {
        let searchable = match clip.kind {
            ClipKind::Text => clip.text.to_lowercase(),
            ClipKind::Image => format!("image {}", clip.image.as_deref().unwrap_or("")),
            ClipKind::Files => format!("files {}", clip.text.to_lowercase()),
        };
        let score = if query_lower.is_empty() {
            Some(0.0)
        } else {
            fuzzy::score_terms(&query_lower, &searchable)
        };
        let Some(score) = score else {
            continue;
        };
        let age = human_age(clip.copied_at);
        let (title, subtitle, action, icon) = match clip.kind {
            ClipKind::Image => {
                let path = clip.image_path().unwrap_or_default();
                let image_label = image_dimensions_label(&path);
                let title = match &image_label {
                    Some(label) => tr("Image {}").replacen("{}", label, 1),
                    None => tr("Image").to_string(),
                };
                let subtitle = match &image_label {
                    Some(label) => format!("{} · {label} · {age}", tr("Clipboard · Image")),
                    None => format!("{} · {age}", tr("Clipboard · Image")),
                };
                (title, subtitle, Action::CopyImage(path.clone()), Some(path))
            }
            ClipKind::Files => {
                let files = clip.files();
                let first = files
                    .first()
                    .and_then(|path| std::path::Path::new(path).file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("files");
                let title = if files.len() == 1 {
                    truncate_chars(first, 76)
                } else {
                    truncate_chars(&format!("{} files · {first}", files.len()), 76)
                };
                let subtitle = if files.len() == 1 {
                    tr("Clipboard · {} file · {age}")
                        .replacen("{}", &files.len().to_string(), 1)
                        .replacen("{age}", &age, 1)
                } else {
                    tr("Clipboard · {} files · {age}")
                        .replacen("{}", &files.len().to_string(), 1)
                        .replacen("{age}", &age, 1)
                };
                let paths: Vec<std::path::PathBuf> =
                    files.iter().map(std::path::PathBuf::from).collect();
                (
                    title,
                    subtitle,
                    Action::CopyFiles(paths.clone()),
                    paths.first().cloned(),
                )
            }
            ClipKind::Text => {
                let first_line = clip
                    .text
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");
                let mut item = LauncherItem::new(
                    format!("clip:{index}"),
                    truncate_chars(first_line.trim(), 76),
                    format!(
                        "{} · {age} · {} chars",
                        tr("Clipboard"),
                        clip.text.chars().count()
                    ),
                    ItemKind::Clipboard,
                    Action::CopyText(clip.text.clone()),
                )
                .with_badge("CLIP")
                .with_copy_text(clip.text.clone());
                item.score = score;
                items.push(item);
                continue;
            }
        };
        let mut item = LauncherItem::new(
            format!("clip:{index}"),
            title,
            subtitle,
            ItemKind::Clipboard,
            action,
        )
        .with_badge("CLIP");
        item.score = score;
        if let Some(path) = icon {
            if path.exists() {
                if matches!(clip.kind, ClipKind::Image | ClipKind::Files) {
                    item.path = Some(path.clone());
                }
                item.icon_path = Some(path);
            }
        }
        items.push(item);
    }
    if !query_lower.is_empty() {
        items.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    items.truncate(config.max_results);
    if items.is_empty() {
        if !config.clipboard_enabled {
            let mut item = info_item(
                "clipboard:disabled",
                tr("Clipboard history is off"),
                tr("Enable it in Settings › Clipboard to start recording copies"),
            );
            item.action = Action::Settings(Some(SettingsTab::Clipboard));
            items.push(item);
        } else {
            items.push(info_item(
                "clipboard:empty",
                if query.is_empty() {
                    tr("No clipboard history yet")
                } else {
                    tr("No matching clips")
                },
                tr("Copy some text, an image or files, then search again"),
            ));
        }
    }
    CoreSearchResult {
        items,
        section: tr("Clipboard History").into(),
    }
}

fn image_dimensions_label(path: &std::path::Path) -> Option<String> {
    let reader = image::ImageReader::open(path).ok()?;
    let dimensions = reader.into_dimensions().ok()?;
    Some(format!("{}×{}", dimensions.0, dimensions.1))
}

fn snippet_results(query: &str, snippets: &[Snippet]) -> CoreSearchResult {
    let query = query.trim();
    let query_lower = query.to_lowercase();
    let mut items = Vec::new();
    for snippet in snippets {
        let haystack =
            format!("{} {} {}", snippet.name, snippet.keyword, snippet.content).to_lowercase();
        let score = if query_lower.is_empty() {
            Some(0.0)
        } else {
            fuzzy::score_terms(&query_lower, &haystack)
        };
        let Some(score) = score else {
            continue;
        };
        let subtitle = if snippet.keyword.trim().is_empty() {
            tr("Snippet · {}").replacen(
                "{}",
                &truncate_chars(&snippet.content.replace('\n', " "), 72),
                1,
            )
        } else {
            tr("Snippet · {} · {}")
                .replacen("{}", &snippet.keyword, 1)
                .replacen(
                    "{}",
                    &truncate_chars(&snippet.content.replace('\n', " "), 64),
                    1,
                )
        };
        let mut item = LauncherItem::new(
            format!("snippet:{}", snippet.name),
            snippet.name.clone(),
            subtitle,
            ItemKind::Snippet,
            Action::CopyText(snippet.content.clone()),
        )
        .with_badge("SNIP")
        .with_copy_text(snippet.content.clone());
        item.score = score;
        items.push(item);
    }
    items.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if items.is_empty() {
        items.push(info_item(
            "snippets:empty",
            if snippets.is_empty() {
                tr("No snippets configured")
            } else {
                tr("No matching snippets")
            },
            tr("Add snippets in Settings › Clipboard, then search again"),
        ));
    }
    CoreSearchResult {
        items,
        section: tr("Snippets").into(),
    }
}

/// Build launcher items for an enabled extension command or command menu.
pub fn extension_search(
    query: &str,
    manager: &ExtensionManager,
    max_results: usize,
) -> Option<CoreSearchResult> {
    let matched = manager.match_query(query)?;
    let mut items = Vec::new();
    let section = match &matched {
        ExtensionQuery::Command { extension, .. } | ExtensionQuery::Menu { extension, .. } => {
            format!("{} · {}", tr("Extension"), extension.name)
        }
    };
    match matched {
        ExtensionQuery::Command {
            extension,
            command,
            args,
            keyword,
        } => {
            let id = format!("extension:{}:{}", extension.id, command.id);
            let description = command.description.trim();
            let subtitle = if description.is_empty() {
                format!("{} · {}", extension.name, tr("press Enter"))
            } else {
                format!("{} · {description}", extension.name)
            };
            match command.input {
                InputMode::Required if args.trim().is_empty() => {
                    let mut item = LauncherItem::new(
                        id,
                        format!("{} {}", tr("Type an argument for"), command.name),
                        format!("{} · {}", extension.name, keyword),
                        ItemKind::Extension,
                        Action::Autocomplete(format!("{keyword} ")),
                    )
                    .with_badge(extension.name.clone());
                    item.valid = false;
                    items.push(item);
                }
                InputMode::None if !args.trim().is_empty() => {
                    let mut item = LauncherItem::new(
                        id,
                        tr("{} takes no arguments")
                            .replacen("{}", &command.name, 1)
                            .to_string(),
                        tr("Clear the text after `{}`").replacen("{}", &keyword, 1),
                        ItemKind::Info,
                        Action::None,
                    )
                    .with_badge(extension.name.clone());
                    item.valid = false;
                    items.push(item);
                }
                _ => {
                    let mut item = LauncherItem::new(
                        id,
                        command.name.clone(),
                        subtitle,
                        ItemKind::Extension,
                        Action::ExtensionCommand {
                            extension_id: extension.id.clone(),
                            command_id: command.id.clone(),
                            args,
                            keyword,
                        },
                    )
                    .with_badge(extension.name.clone());
                    item.score = 100.0;
                    items.push(item);
                }
            }
        }
        ExtensionQuery::Menu {
            extension,
            commands,
            filter,
        } => {
            if commands.is_empty() {
                let mut item = LauncherItem::new(
                    format!("extension:{}:no-match", extension.id),
                    tr("No matching commands"),
                    format!("{} · {} · {}", tr("Extension"), extension.name, filter),
                    ItemKind::Info,
                    Action::None,
                )
                .with_badge(extension.name.clone());
                item.valid = false;
                items.push(item);
            } else {
                for command in commands {
                    let id = format!("extension:{}:{}", extension.id, command.id);
                    let description = command.description.trim();
                    let subtitle = if description.is_empty() {
                        let keywords = extension.command_keywords(&command).join(", ");
                        if keywords.is_empty() {
                            extension.name.clone()
                        } else {
                            format!("{} · {keywords}", extension.name)
                        }
                    } else {
                        format!("{} · {description}", extension.name)
                    };
                    let action = match command.input {
                        InputMode::Required => {
                            let keyword = extension
                                .command_primary_keyword(&command)
                                .or_else(|| extension.keywords.first().cloned())
                                .unwrap_or_default();
                            Action::Autocomplete(format!("{keyword} "))
                        }
                        InputMode::Optional | InputMode::None => Action::ExtensionCommand {
                            extension_id: extension.id.clone(),
                            command_id: command.id.clone(),
                            args: String::new(),
                            keyword: extension
                                .command_primary_keyword(&command)
                                .or_else(|| extension.keywords.first().cloned())
                                .unwrap_or_default(),
                        },
                    };
                    let item = LauncherItem::new(
                        id,
                        command.name.clone(),
                        subtitle,
                        ItemKind::Extension,
                        action,
                    )
                    .with_badge(extension.name.clone());
                    items.push(item);
                }
            }
        }
    }
    items.truncate(max_results);
    Some(CoreSearchResult { items, section })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileindex::FileEntry;
    use crate::platform::apps::{parse_desktop_entry, AppEntry};
    use std::path::PathBuf;

    fn app(name: &str) -> AppEntry {
        AppEntry {
            id: format!("app:{name}"),
            name: name.into(),
            name_lower: name.to_lowercase(),
            alias_lower: String::new(),
            keyword_lower: String::new(),
            description_lower: String::new(),
            path_lower: String::new(),
            pinyin_lower: crate::pinyin::search_terms_lower(name),
            path: PathBuf::from(format!("/Applications/{name}.app")),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        }
    }

    fn file_index() -> FileIndex {
        FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/Documents/budget.xlsx"),
                name_lower: "budget.xlsx".into(),
                rel_lower: "documents/budget.xlsx".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 10,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        }
    }

    #[test]
    fn normal_search_ranks_and_includes_calc() {
        let config = Config::default();
        let usage = UsageStore::default();
        let apps = vec![app("Google Chrome"), app("Terminal")];
        let files = file_index();
        let result = core_search(
            "chrome",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Google Chrome");
        assert_eq!(result.items[0].kind, ItemKind::Application);
        let result = core_search(
            "2+2",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "= 4");
        assert_eq!(result.items[0].kind, ItemKind::Calculation);
    }

    #[test]
    fn applications_rank_above_matching_files() {
        let config = Config::default();
        let usage = UsageStore::default();
        let apps = vec![app("Notes")];
        let files = FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/notes.txt"),
                name_lower: "notes.txt".into(),
                rel_lower: "notes.txt".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 10,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "notes",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].kind, ItemKind::Application);
        assert_eq!(result.items[0].title, "Notes");
        assert!(result.items.iter().any(|item| item.kind == ItemKind::File));
    }

    #[test]
    fn relevant_files_outrank_noisy_app_metadata() {
        let config = Config::default();
        let usage = UsageStore::default();
        let noisy = AppEntry {
            id: "app:qtcreator".into(),
            name: "Qt Creator".into(),
            name_lower: "qt creator".into(),
            alias_lower: "qt creator org.qt-project.qtcreator".into(),
            keyword_lower: "qt creator org.qt-project.qtcreator".into(),
            description_lower:
                "qt creator org.qt-project.qtcreator the ide of choice for qt development. qtcreator"
                    .into(),
            path_lower: "org.qt-project.qtcreator qtcreator".into(),
            pinyin_lower: String::new(),
            path: PathBuf::from("/usr/share/applications/org.qt-project.qtcreator.desktop"),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        };
        let viewer = AppEntry {
            id: "app:viewer".into(),
            name: "Document Viewer".into(),
            name_lower: "document viewer".into(),
            alias_lower: String::new(),
            keyword_lower: String::new(),
            description_lower: "document viewer view pdf documents".into(),
            path_lower: "org.gnome.papers papers".into(),
            pinyin_lower: String::new(),
            path: PathBuf::from("/usr/share/applications/viewer.desktop"),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        };
        let files = FileIndex {
            entries: vec![
                FileEntry {
                    path: PathBuf::from("/home/user/Downloads/report.pdf"),
                    name_lower: "report.pdf".into(),
                    rel_lower: "downloads/report.pdf".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
                FileEntry {
                    path: PathBuf::from("/home/user/pictures/drafts/final.txt"),
                    name_lower: "final.txt".into(),
                    rel_lower: "pictures/drafts/final.txt".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
            ],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "pdf",
            &config,
            &[noisy, viewer],
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "report.pdf");
        assert_eq!(result.items[0].kind, ItemKind::File);
        assert!(
            result.items.iter().all(|item| item.title != "Qt Creator"),
            "unrelated app metadata must not be recommended: {:?}",
            result
                .items
                .iter()
                .map(|item| &item.title)
                .collect::<Vec<_>>()
        );
        assert!(
            result
                .items
                .iter()
                .any(|item| item.title == "Document Viewer"),
            "a real pdf keyword match should still be included"
        );
    }

    #[test]
    fn app_name_alias_and_path_weights_are_separate() {
        let config = Config::default();
        let usage = UsageStore::default();
        let path_only = AppEntry {
            id: "app:path".into(),
            name: "Tool".into(),
            name_lower: "tool".into(),
            alias_lower: String::new(),
            keyword_lower: String::new(),
            description_lower: String::new(),
            path_lower: "masterpdfeditor5".into(),
            pinyin_lower: String::new(),
            path: PathBuf::from("/usr/share/applications/masterpdfeditor5.desktop"),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        };
        let alias_app = AppEntry {
            id: "app:alias".into(),
            name: "Doc Tool".into(),
            name_lower: "doc tool".into(),
            alias_lower: "pdf helper".into(),
            keyword_lower: String::new(),
            description_lower: String::new(),
            path_lower: String::new(),
            pinyin_lower: String::new(),
            path: PathBuf::from("/usr/share/applications/doctool.desktop"),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        };
        let files = FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/Downloads/report.pdf"),
                name_lower: "report.pdf".into(),
                rel_lower: "downloads/report.pdf".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 10,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "pdf",
            &config,
            &[path_only, alias_app],
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        let titles: Vec<&str> = result
            .items
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        assert_eq!(titles[0], "Doc Tool", "alias match should rank first");
        assert_eq!(
            titles[1], "report.pdf",
            "file name should beat path-only app"
        );
        let path_pos = titles
            .iter()
            .position(|title| *title == "Tool")
            .expect("path-only match may still appear lower down");
        assert!(
            path_pos > 1,
            "path-only app must rank below the file: {titles:?}"
        );
    }

    #[test]
    fn alternate_name_and_pinyin_match_beat_files() {
        let config = Config::default();
        let usage = UsageStore::default();
        let wechat = AppEntry {
            id: "app:wechat".into(),
            name: "微信".into(),
            name_lower: "微信".into(),
            alias_lower: "wechat".into(),
            keyword_lower: String::new(),
            description_lower: "wechat desktop".into(),
            path_lower: "wechat".into(),
            pinyin_lower: "wx".into(),
            path: PathBuf::from("/usr/share/applications/wechat.desktop"),
            launch: None,
            keywords: String::new(),
            icon_path: None,
        };
        let files = FileIndex {
            entries: vec![
                FileEntry {
                    path: PathBuf::from("/home/user/wechat"),
                    name_lower: "wechat".into(),
                    rel_lower: "wechat".into(),
                    pinyin_lower: String::new(),
                    is_dir: true,
                    size: 0,
                    modified: 0,
                },
                FileEntry {
                    path: PathBuf::from("/home/user/wechat.txt"),
                    name_lower: "wechat.txt".into(),
                    rel_lower: "wechat.txt".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
                FileEntry {
                    path: PathBuf::from("/home/user/wx.txt"),
                    name_lower: "wx.txt".into(),
                    rel_lower: "wx.txt".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
            ],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "wechat",
            &config,
            std::slice::from_ref(&wechat),
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "微信");
        assert_eq!(result.items[0].kind, ItemKind::Application);
        assert!(
            result
                .items
                .iter()
                .skip(1)
                .any(|item| item.title == "wechat"),
            "matching file should still be listed below the app"
        );

        let result = core_search(
            "wx",
            &config,
            std::slice::from_ref(&wechat),
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "微信");
        assert_eq!(result.items[0].kind, ItemKind::Application);
    }

    #[test]
    fn system_commands_match_loosely_and_rank_first() {
        let config = Config::default();
        let usage = UsageStore::default();
        let apps = vec![app("Trash")];
        let result = core_search(
            "trash",
            &config,
            &apps,
            &FileIndex::default(),
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Empty Trash");
        assert_eq!(result.items[0].kind, ItemKind::Command);
        assert_eq!(result.items[0].badge.as_deref(), Some("SYSTEM"));

        let result = core_search(
            "lock s",
            &config,
            &apps,
            &FileIndex::default(),
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Lock Screen");

        let result = core_search(
            "lock",
            &config,
            &apps,
            &FileIndex::default(),
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.section, "Commands");
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].title, "Lock Screen");
    }

    #[test]
    fn default_aliases_provide_web_searches_without_builtin_entries() {
        let config = Config::default();
        let usage = UsageStore::default();
        let result = core_search(
            "g rust launcher",
            &config,
            &[],
            &FileIndex::default(),
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.section, "Alias · Google");
        assert!(result.items[0]
            .action_url_for_test()
            .contains("rust%20launcher"));
        let result = core_search(
            "unlikelyqueryxyz",
            &config,
            &[],
            &FileIndex::default(),
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert!(result.items.is_empty());
        assert_ne!(result.section, "Web Searches");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn file_search_treats_appimage_as_application() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "kestrel-file-appimage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("Demo.AppImage");
        std::fs::write(&app, b"#!/bin/sh\n").unwrap();
        let mut permissions = std::fs::metadata(&app).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&app, permissions).unwrap();
        let files = FileIndex {
            entries: vec![FileEntry {
                path: app.clone(),
                name_lower: "demo.appimage".into(),
                rel_lower: "demo.appimage".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 12,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        let config = Config::default();
        let result = core_search(
            "demo",
            &config,
            &[],
            &files,
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        let item = result
            .items
            .iter()
            .find(|item| item.kind == ItemKind::Application)
            .expect("file search should surface the AppImage as an application");
        assert_eq!(item.badge.as_deref(), Some("APP"));
        match &item.action {
            Action::Launch(spec) => assert_eq!(PathBuf::from(&spec.program), app),
            other => panic!("expected Launch action, got {other:?}"),
        }
        // Explicit `find` still reveals the file instead of launching it.
        let find = core_search(
            "find demo",
            &config,
            &[],
            &files,
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert!(matches!(find.items[0].action, Action::Reveal(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_and_find_use_file_index() {
        let config = Config::default();
        let result = core_search(
            "open budget",
            &config,
            &[],
            &file_index(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items.len(), 1);
        assert!(matches!(result.items[0].action, Action::OpenPath(_)));
        let result = core_search(
            "find budget",
            &config,
            &[],
            &file_index(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert!(matches!(result.items[0].action, Action::Reveal(_)));
    }

    #[test]
    fn short_prefixes_narrow_to_files_media_and_apps() {
        let config = Config::default();
        let usage = UsageStore::default();
        let apps = vec![app("Budget Planner"), app("Media Player")];
        let files = FileIndex {
            entries: vec![
                FileEntry {
                    path: PathBuf::from("/home/user/Documents/budget.xlsx"),
                    name_lower: "budget.xlsx".into(),
                    rel_lower: "documents/budget.xlsx".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
                FileEntry {
                    path: PathBuf::from("/home/user/Pictures/budget-cover.jpg"),
                    name_lower: "budget-cover.jpg".into(),
                    rel_lower: "pictures/budget-cover.jpg".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
                FileEntry {
                    path: PathBuf::from("/home/user/Documents/budget.pdf"),
                    name_lower: "budget.pdf".into(),
                    rel_lower: "documents/budget.pdf".into(),
                    pinyin_lower: String::new(),
                    is_dir: false,
                    size: 10,
                    modified: 0,
                },
            ],
            truncated: false,
            ready: true,
        };
        let files_only = core_search(
            "f budget",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(files_only.section, "Files · f");
        assert!(files_only
            .items
            .iter()
            .all(|item| item.kind == ItemKind::File));
        assert!(files_only
            .items
            .iter()
            .any(|item| item.title == "budget.xlsx"));
        assert!(!files_only
            .items
            .iter()
            .any(|item| item.title == "Budget Planner"));

        let media_only = core_search(
            "fm budget",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(media_only.section, "Media · fm");
        assert_eq!(media_only.items.len(), 1);
        assert_eq!(media_only.items[0].title, "budget-cover.jpg");

        let apps_only = core_search(
            "a budget",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(apps_only.section, "Applications · a");
        assert_eq!(apps_only.items.len(), 1);
        assert_eq!(apps_only.items[0].title, "Budget Planner");

        // A single letter without a following space must still behave like a
        // normal query rather than entering the exclusive prefix mode.
        let normal = core_search(
            "a",
            &config,
            &apps,
            &files,
            &usage,
            &ClipboardHistory::default(),
            &[],
        );
        assert_ne!(normal.section, "Applications · a");
        assert!(!normal.section.is_empty());
    }

    #[test]
    fn shell_prefix_opens_terminal() {
        let config = Config::default();
        let empty = core_search(
            ">",
            &config,
            &[],
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(empty.section, "Terminal");
        assert!(
            matches!(&empty.items[0].action, Action::RunShell(command) if command.is_empty()),
            "empty > should open an interactive terminal"
        );
        let result = core_search(
            "> ping example.com",
            &config,
            &[],
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.section, "Terminal");
        assert!(
            matches!(&result.items[0].action, Action::RunShell(command) if command == "ping example.com")
        );
    }

    #[test]
    fn clipboard_search_accepts_short_keyword_and_aliases() {
        let config = Config::default();
        let mut clipboard = ClipboardHistory::default();
        assert!(clipboard.add("budget 2026 invoice".into(), 100, 200, 7));
        for query in [
            "clip",
            "cb",
            "clipboard",
            "clip inv",
            "cb 2026",
            "clipboard budget",
        ] {
            let result = core_search(
                query,
                &config,
                &[],
                &FileIndex::default(),
                &UsageStore::default(),
                &clipboard,
                &[],
            );
            assert_eq!(result.section, "Clipboard History", "query: {query}");
            assert_eq!(
                result.items[0].title, "budget 2026 invoice",
                "query: {query}"
            );
        }
        let result = core_search(
            "clipfoo",
            &config,
            &[],
            &FileIndex::default(),
            &UsageStore::default(),
            &clipboard,
            &[],
        );
        assert_ne!(result.section, "Clipboard History");
    }

    #[test]
    fn snippets_search_and_copy() {
        let config = Config::default();
        let snippets = vec![Snippet {
            name: "Signature".into(),
            keyword: "sig".into(),
            content: "Best regards".into(),
        }];
        let result = core_search(
            "snip sig",
            &config,
            &[],
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &snippets,
        );
        assert_eq!(result.items[0].title, "Signature");
        assert!(matches!(result.items[0].action, Action::CopyText(_)));
    }

    #[test]
    fn aliases_expand_and_substitute_query() {
        let mut config = Config::default();
        config.aliases.push(Alias {
            name: "Wiki search".into(),
            keyword: "wk".into(),
            action: ShortcutAction::Url {
                url: "https://example.com/q?q={query}".into(),
            },
        });
        config.aliases.push(Alias {
            name: "Terminal".into(),
            keyword: "term".into(),
            action: ShortcutAction::App {
                name: "Terminal".into(),
            },
        });
        let apps = vec![app("Terminal")];
        let result = core_search(
            "wk rust",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Wiki search");
        assert_eq!(
            result.items[0].action_url_for_test(),
            "https://example.com/q?q=rust"
        );
        let result = core_search(
            "term",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Terminal");
        assert!(matches!(
            result.items[0].action,
            Action::OpenPath(_) | Action::Launch(_)
        ));
    }

    #[test]
    fn aliases_stay_first_but_keep_application_and_file_matches() {
        let mut config = Config::default();
        config.aliases.push(Alias {
            name: "Work notes".into(),
            keyword: "notes".into(),
            action: ShortcutAction::Url {
                url: "https://example.com/notes".into(),
            },
        });
        let apps = vec![app("Notes")];
        let files = FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/notes.txt"),
                name_lower: "notes.txt".into(),
                rel_lower: "notes.txt".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 10,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "notes",
            &config,
            &apps,
            &files,
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].badge.as_deref(), Some("ALIAS"));
        assert!(result
            .items
            .iter()
            .any(|item| item.kind == ItemKind::Application));
        assert!(result.items.iter().any(|item| item.kind == ItemKind::File));
    }

    #[test]
    fn alias_target_equal_to_an_application_is_not_listed_twice() {
        let mut config = Config::default();
        config.aliases.push(Alias {
            name: "Terminal".into(),
            keyword: "term".into(),
            action: ShortcutAction::App {
                name: "Terminal".into(),
            },
        });
        let apps = vec![app("Terminal")];
        let result = core_search(
            "term",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].badge.as_deref(), Some("ALIAS"));
        assert_eq!(
            result
                .items
                .iter()
                .filter(|item| item.title == "Terminal")
                .count(),
            1
        );
    }

    #[test]
    fn alias_keyword_keeps_matching_applications_below_it() {
        let config = Config::default();
        let apps = vec![app("Google Chrome")];
        let result = core_search(
            "g",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].kind, ItemKind::WebSearch);
        assert!(result
            .items
            .iter()
            .any(|item| item.kind == ItemKind::Application));
    }

    #[test]
    fn empty_query_shows_favorites_before_applications() {
        let mut config = Config::default();
        config.favorites.push(Favorite {
            id: "fav:docs".into(),
            title: "Docs folder".into(),
            subtitle: "~/docs".into(),
            action: ShortcutAction::Path {
                path: "~/docs".into(),
            },
        });
        let apps = vec![app("Calculator")];
        let result = core_search(
            "",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "Docs folder");
        assert_eq!(result.items[0].badge.as_deref(), Some("PIN"));
        assert!(result.section.contains("Favorites"));
    }

    #[test]
    fn matching_favorites_rank_above_ordinary_applications() {
        let mut config = Config::default();
        config.favorites.push(Favorite {
            id: "fav:notes".into(),
            title: "Notes".into(),
            subtitle: "Pinned".into(),
            action: ShortcutAction::Url {
                url: "https://example.com/notes".into(),
            },
        });
        let apps = vec![app("Notes")];
        let result = core_search(
            "notes",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].badge.as_deref(), Some("PIN"));
        assert_eq!(result.items[1].kind, ItemKind::Application);
    }

    #[test]
    fn async_file_outcome_matches_sync_file_results() {
        let config = Config::default();
        let files = FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/budget.txt"),
                name_lower: "budget.txt".into(),
                rel_lower: "budget.txt".into(),
                pinyin_lower: String::new(),
                is_dir: false,
                size: 10,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        match search_files_for_query("budget", &config, &files, &UsageStore::default()) {
            FileSearchOutcome::Append(items) => {
                assert_eq!(items.len(), 1);
                let result = core_search_with_files(
                    "budget",
                    &config,
                    &[],
                    &items,
                    true,
                    &UsageStore::default(),
                    &ClipboardHistory::default(),
                    &[],
                );
                assert!(result.items.iter().any(|item| item.title == "budget.txt"));
            }
            _ => panic!("ordinary query must append file items"),
        }
        match search_files_for_query("find budget", &config, &files, &UsageStore::default()) {
            FileSearchOutcome::Exclusive(result) => {
                assert_eq!(result.items[0].title, "budget.txt");
            }
            _ => panic!("explicit file query must produce an exclusive list"),
        }
        assert!(pending_file_search("open budget").is_some());
        assert!(pending_file_search("f budget").is_some());
        assert_eq!(
            pending_file_search("fm budget").map(|result| result.section),
            Some("Media · fm".to_string())
        );
        assert!(pending_file_search("a budget").is_none());
        assert!(pending_file_search("budget").is_none());
    }

    #[test]
    fn extension_priority_keeps_other_matches_below_it() {
        let config = Config::default();
        let apps = vec![app("DS Viewer")];
        let extension = CoreSearchResult {
            items: vec![LauncherItem::new(
                "extension:ds:open",
                "DeepSeek",
                "Extension · DeepSeek",
                ItemKind::Extension,
                Action::None,
            )],
            section: "Extension · DeepSeek".into(),
        };
        let result = core_search_with_files_and_extension(
            "ds",
            &config,
            &apps,
            &[],
            false,
            Some(extension),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert_eq!(result.items[0].title, "DeepSeek");
        assert_eq!(result.items[0].kind, ItemKind::Extension);
        assert!(result
            .items
            .iter()
            .skip(1)
            .any(|item| item.kind == ItemKind::Application));
    }

    #[test]
    fn rich_clipboard_items_render_with_actions() {
        let config = Config {
            clipboard_enabled: true,
            ..Config::default()
        };
        let mut history = ClipboardHistory::default();
        history.add_image("clip-test.png".into(), 10, 10, 0);
        history.add_files(vec!["/tmp/a.txt".into(), "/tmp/b.txt".into()], 11, 10, 0);
        let result = core_search(
            "clip",
            &config,
            &[],
            &FileIndex::default(),
            &UsageStore::default(),
            &history,
            &[],
        );
        assert_eq!(result.items[0].title, "2 files · a.txt");
        assert!(matches!(result.items[0].action, Action::CopyFiles(_)));
        assert_eq!(result.items[1].title, "Image");
        assert!(matches!(result.items[1].action, Action::CopyImage(_)));
    }

    // A tiny test-only helper for inspecting web actions.
    trait ActionUrlForTest {
        fn action_url_for_test(&self) -> String;
    }
    impl ActionUrlForTest for LauncherItem {
        fn action_url_for_test(&self) -> String {
            match &self.action {
                Action::OpenUrl(url) => url.clone(),
                _ => String::new(),
            }
        }
    }

    #[test]
    fn desktop_entry_helper_is_available() {
        let entry = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo %U\n",
            std::path::Path::new("/tmp/demo.desktop"),
        );
        assert!(entry.is_some());
    }

    #[test]
    fn pinyin_finds_system_apps_with_english_names() {
        let config = Config::default();
        let calculator = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Calculator\nExec=gnome-calculator\n",
            std::path::Path::new("/usr/share/applications/org.gnome.Calculator.desktop"),
        )
        .expect("calculator desktop entry should parse");
        let calendar = parse_desktop_entry(
            "[Desktop Entry]\nType=Application\nName=Calendar\nExec=gnome-calendar\n",
            std::path::Path::new("/usr/share/applications/org.gnome.Calendar.desktop"),
        )
        .expect("calendar desktop entry should parse");
        let apps = vec![calculator, calendar];
        for (query, expected) in [
            ("jisuanqi", "Calculator"),
            ("jsq", "Calculator"),
            ("rili", "Calendar"),
            ("rl", "Calendar"),
        ] {
            let result = core_search(
                query,
                &config,
                &apps,
                &FileIndex::default(),
                &UsageStore::default(),
                &ClipboardHistory::default(),
                &[],
            );
            assert_eq!(
                result.items.first().map(|item| item.title.as_str()),
                Some(expected),
                "query {query} should find {expected}"
            );
        }
    }

    #[test]
    fn pinyin_initials_match_chinese_apps_and_files() {
        let config = Config::default();
        let apps = vec![app("微信")];
        let result = core_search(
            "wx",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert!(
            result
                .items
                .iter()
                .any(|item| item.kind == ItemKind::Application && item.title == "微信"),
            "{:?}",
            result
                .items
                .iter()
                .map(|item| &item.title)
                .collect::<Vec<_>>()
        );
        let result = core_search(
            "weixin",
            &config,
            &apps,
            &FileIndex::default(),
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert!(result
            .items
            .iter()
            .any(|item| item.kind == ItemKind::Application && item.title == "微信"));
        let files = FileIndex {
            entries: vec![FileEntry {
                path: PathBuf::from("/home/user/微信.txt"),
                name_lower: "微信.txt".into(),
                rel_lower: "微信.txt".into(),
                pinyin_lower: "wx.txt".into(),
                is_dir: false,
                size: 1,
                modified: 0,
            }],
            truncated: false,
            ready: true,
        };
        let result = core_search(
            "wx",
            &config,
            &[],
            &files,
            &UsageStore::default(),
            &ClipboardHistory::default(),
            &[],
        );
        assert!(result.items.iter().any(|item| item.title == "微信.txt"));
    }
}
