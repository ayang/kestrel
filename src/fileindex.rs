//! Bounded, background-friendly home directory index for file search.
//!
//! The index deliberately avoids hidden folders and common build/vendor
//! directories, caps the number of entries, and never follows symlinks. It is
//! cached as JSON so subsequent launches become searchable immediately while a
//! background refresh runs.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fuzzy;
use crate::platform::paths;
use crate::util::{atomic_write, expand_tilde};

const CACHE_VERSION: u32 = 5;

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name_lower: String,
    /// Path relative to the search root, lowercase. This is what the matcher
    /// scores for path-like queries.
    pub rel_lower: String,
    /// Lowercase pinyin initials of the file name (`微信.txt` → `wx.txt`).
    pub pinyin_lower: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
}

impl FileEntry {
    /// Whether this entry is a regular image, audio or video file.
    pub fn is_media(&self) -> bool {
        !self.is_dir && is_media_name(&self.name_lower)
    }
}

fn is_media_name(name_lower: &str) -> bool {
    let Some((_, extension)) = name_lower.rsplit_once('.') else {
        return false;
    };
    matches!(
        extension,
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "bmp"
            | "svg"
            | "tif"
            | "tiff"
            | "heic"
            | "heif"
            | "avif"
            | "ico"
            | "mp4"
            | "m4v"
            | "mkv"
            | "avi"
            | "mov"
            | "webm"
            | "flv"
            | "wmv"
            | "mpg"
            | "mpeg"
            | "ts"
            | "3gp"
            | "ogv"
            | "mp3"
            | "flac"
            | "wav"
            | "m4a"
            | "aac"
            | "ogg"
            | "opus"
            | "wma"
            | "aiff"
            | "aif"
            | "mid"
            | "midi"
            | "amr"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKindFilter {
    All,
    Media,
}

#[derive(Clone, Debug, Default)]
pub struct FileIndex {
    pub entries: Vec<FileEntry>,
    pub truncated: bool,
    pub ready: bool,
}

#[derive(Clone, Debug)]
pub struct IndexConfig {
    pub roots: Vec<PathBuf>,
    pub max_entries: usize,
    pub max_depth: usize,
    pub include_hidden: bool,
}

impl IndexConfig {
    pub fn from_config(config: &crate::config::Config) -> Self {
        let mut roots: Vec<PathBuf> = config
            .file_roots
            .iter()
            .map(|root| expand_tilde(root.trim()))
            .filter(|root| !root.as_os_str().is_empty())
            .collect();
        if roots.is_empty() {
            roots.push(paths::home_dir());
        }
        Self {
            roots,
            max_entries: config.file_index_max,
            max_depth: config.file_index_depth,
            include_hidden: config.include_hidden_files,
        }
    }
}

fn skipped_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "node_modules"
            | "target"
            | "__pycache__"
            | "venv"
            | ".venv"
            | ".git"
            | ".hg"
            | ".svn"
            | "library"
            | "appdata"
            | "$recycle.bin"
            | "system volume information"
    ) || lower.ends_with(".framework")
        || lower.ends_with(".bundle")
}

fn is_macos_app_bundle_name(name: &str) -> bool {
    cfg!(target_os = "macos") && name.to_ascii_lowercase().ends_with(".app")
}

fn is_windows_shortcut(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".lnk") || lower.ends_with(".url")
}

/// Build the index synchronously. Callers should run this on a worker thread.
/// `progress` is called with the entry count every 512 discovered entries.
pub fn build_index<F: FnMut(usize)>(config: &IndexConfig, mut progress: F) -> FileIndex {
    let mut index = FileIndex {
        ready: true,
        ..Default::default()
    };
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    'roots: for root in &config.roots {
        if !root.is_dir() {
            continue;
        }
        let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
        queue.push_back((root.clone(), 0));
        while let Some((dir, depth)) = queue.pop_front() {
            if depth >= config.max_depth {
                continue;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<_> = read_dir.flatten().collect();
            children.sort_by_key(|entry| entry.file_name());
            for entry in children {
                if index.entries.len() >= config.max_entries {
                    index.truncated = true;
                    break 'roots;
                }
                let name_os = entry.file_name();
                let name = name_os.to_string_lossy();
                if !config.include_hidden && name.starts_with('.') {
                    continue;
                }
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() {
                    continue;
                }
                let is_dir = file_type.is_dir();
                if !is_dir && !file_type.is_file() {
                    continue;
                }
                if is_dir && skipped_dir(&name) {
                    continue;
                }
                let is_app_bundle = is_dir && is_macos_app_bundle_name(&name);
                // Windows shortcuts are application/URL launchers handled by
                // the application index, not plain files.
                #[cfg(windows)]
                if !is_dir && is_windows_shortcut(&name) {
                    continue;
                }
                let path = entry.path();
                if !seen_paths.insert(path.clone()) {
                    continue;
                }
                let metadata = entry.metadata().ok();
                let size = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
                let modified = metadata
                    .and_then(|meta| meta.modified().ok())
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                let rel = path.strip_prefix(root).unwrap_or(&path);
                let rel_lower = rel.to_string_lossy().to_lowercase();
                let name_lower = name.to_lowercase();
                index.entries.push(make_entry(
                    path.clone(),
                    &name_lower,
                    rel_lower,
                    is_dir,
                    size,
                    modified,
                ));
                if is_dir && !is_app_bundle {
                    queue.push_back((path, depth + 1));
                }
                if index.entries.len() % 512 == 0 {
                    progress(index.entries.len());
                }
            }
        }
    }
    progress(index.entries.len());
    index
}

fn make_entry(
    path: PathBuf,
    name_lower: &str,
    rel_lower: String,
    is_dir: bool,
    size: u64,
    modified: u64,
) -> FileEntry {
    FileEntry {
        pinyin_lower: crate::pinyin::search_terms_lower(name_lower),
        path,
        name_lower: name_lower.to_string(),
        rel_lower,
        is_dir,
        size,
        modified,
    }
}

/// Patch emitted by the filesystem watcher after a debounced batch of changes.
#[derive(Clone, Debug, Default)]
pub struct IncrementalUpdate {
    pub upserts: Vec<FileEntry>,
    pub removals: Vec<PathBuf>,
}

impl IncrementalUpdate {
    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.removals.is_empty()
    }
}

impl FileIndex {
    /// Apply an incremental patch from the watcher. Returns whether anything
    /// changed in the index.
    pub fn apply_update(&mut self, update: &IncrementalUpdate) -> bool {
        let mut changed = false;
        if !update.removals.is_empty() {
            let removals: HashSet<&Path> = update
                .removals
                .iter()
                .map(|removed| removed.as_path())
                .collect();
            let before = self.entries.len();
            self.entries.retain(|entry| {
                // Check ancestors instead of scanning every removal for every
                // entry; large directory removals otherwise become O(N*M).
                let mut candidate = Some(entry.path.as_path());
                while let Some(path) = candidate {
                    if removals.contains(path) {
                        return false;
                    }
                    candidate = path.parent();
                }
                true
            });
            changed |= self.entries.len() != before;
        }
        if !update.upserts.is_empty() {
            let positions: Option<HashMap<PathBuf, usize>> = if update.upserts.len() > 16 {
                Some(
                    self.entries
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| (entry.path.clone(), index))
                        .collect(),
                )
            } else {
                None
            };
            for entry in &update.upserts {
                let existing = positions
                    .as_ref()
                    .and_then(|map| map.get(&entry.path).copied())
                    .or_else(|| self.entries.iter().position(|item| item.path == entry.path));
                match existing {
                    Some(index) => {
                        let current = &self.entries[index];
                        if current.name_lower != entry.name_lower
                            || current.rel_lower != entry.rel_lower
                            || current.pinyin_lower != entry.pinyin_lower
                            || current.is_dir != entry.is_dir
                            || current.size != entry.size
                            || current.modified != entry.modified
                        {
                            self.entries[index] = entry.clone();
                            changed = true;
                        }
                    }
                    None => {
                        self.entries.push(entry.clone());
                        changed = true;
                    }
                }
            }
        }
        changed
    }
}

fn root_for_path<'a>(roots: &'a [PathBuf], path: &Path) -> Option<&'a PathBuf> {
    roots
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())
}

fn path_allowed(path: &Path, root: &Path, is_dir: bool, config: &IndexConfig) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let components: Vec<_> = rel.components().collect();
    if components.is_empty() || components.len() > config.max_depth {
        return false;
    }
    for (index, component) in components.iter().enumerate() {
        let name = component.as_os_str().to_string_lossy();
        if !config.include_hidden && name.starts_with('.') {
            return false;
        }
        let last = index + 1 == components.len();
        if (is_dir || !last) && skipped_dir(&name) {
            return false;
        }
        if !last && is_macos_app_bundle_name(&name) {
            return false;
        }
    }
    let shortcut = cfg!(windows)
        && !is_dir
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_windows_shortcut);
    !shortcut
}

/// Turn a debounced batch of changed paths into an incremental index patch.
/// Paths that still exist become upserts (directories include their subtree);
/// paths that disappeared become removals (directories remove their subtree).
pub fn collect_updates(config: &IndexConfig, dirty: &[PathBuf]) -> IncrementalUpdate {
    const MAX_INCREMENTAL_UPSERTS: usize = 4_096;

    let mut update = IncrementalUpdate::default();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    for path in dirty {
        if seen.insert(path.clone()) {
            queue.push_back(path.clone());
        }
    }
    while let Some(path) = queue.pop_front() {
        if update.upserts.len() >= MAX_INCREMENTAL_UPSERTS {
            break;
        }
        let Some(root) = root_for_path(&config.roots, &path) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            if update.removals.iter().all(|removed| removed != &path) {
                update.removals.push(path);
            }
            continue;
        };
        if meta.file_type().is_symlink() {
            if update.removals.iter().all(|removed| removed != &path) {
                update.removals.push(path);
            }
            continue;
        }
        let is_dir = meta.is_dir();
        if !path_allowed(&path, root, is_dir, config) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let is_app_bundle = is_dir && is_macos_app_bundle_name(name);
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let size = meta.len();
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let entry = make_entry(
            path.clone(),
            &name.to_lowercase(),
            rel.to_string_lossy().to_lowercase(),
            is_dir,
            size,
            modified,
        );
        update.removals.retain(|removed| removed != &path);
        update.upserts.push(entry);
        if is_dir && !is_app_bundle && queue.len() < MAX_INCREMENTAL_UPSERTS {
            if let Ok(read_dir) = fs::read_dir(&path) {
                for child in read_dir.flatten() {
                    let child_path = child.path();
                    if seen.insert(child_path.clone()) {
                        queue.push_back(child_path);
                        if queue.len() >= MAX_INCREMENTAL_UPSERTS {
                            break;
                        }
                    }
                }
            }
        }
    }
    update
}

/// Whether a changed path could belong to the indexed tree. Used to discard
/// noisy locations (for example AppData on Windows) before the debounce buffer.
fn watcher_path_relevant(config: &IndexConfig, path: &Path) -> bool {
    let Some(root) = root_for_path(&config.roots, path) else {
        return false;
    };
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let components: Vec<_> = rel.components().collect();
    if components.is_empty() || components.len() > config.max_depth {
        return false;
    }
    let last_index = components.len() - 1;
    for (index, component) in components.iter().enumerate() {
        let name = component.as_os_str().to_string_lossy();
        if !config.include_hidden && name.starts_with('.') {
            return false;
        }
        let last = index == last_index;
        if !last && (skipped_dir(&name) || is_macos_app_bundle_name(&name)) {
            return false;
        }
    }
    let shortcut = cfg!(windows)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_windows_shortcut);
    !shortcut
}

fn collect_watched_paths(
    config: &IndexConfig,
    paths: Vec<PathBuf>,
    pending: &mut Vec<PathBuf>,
    seen: &mut HashSet<PathBuf>,
    limit: usize,
) {
    for path in paths {
        if pending.len() >= limit {
            break;
        }
        if !watcher_path_relevant(config, &path) {
            continue;
        }
        if seen.insert(path.clone()) {
            pending.push(path);
        }
    }
}

/// Watch the configured roots and invoke `on_update` with debounced patches.
/// Blocks until `stop` disconnects or receives a message.
pub fn run_watcher_blocking<F>(
    config: IndexConfig,
    stop: crossbeam_channel::Receiver<()>,
    mut on_update: F,
) -> Result<(), String>
where
    F: FnMut(IncrementalUpdate),
{
    use crossbeam_channel::{select, unbounded, RecvTimeoutError};
    use notify::{RecursiveMode, Watcher};
    use std::time::{Duration, Instant};

    const QUIET_PERIOD: Duration = Duration::from_millis(350);
    const MAX_BATCH_WAIT: Duration = Duration::from_millis(1_200);
    const MAX_DIRTY_PATHS: usize = 4_096;

    let (event_tx, event_rx) = unbounded::<Result<notify::Event, notify::Error>>();
    let mut watcher = notify::recommended_watcher(move |event| {
        let _ = event_tx.send(event);
    })
    .map_err(|error| format!("Could not create file watcher: {error}"))?;
    let mut watched_any = false;
    for root in &config.roots {
        if !root.is_dir() {
            continue;
        }
        match watcher.watch(root, RecursiveMode::Recursive) {
            Ok(()) => watched_any = true,
            Err(error) => eprintln!(
                "kestrel: could not watch {} for changes: {error}",
                root.display()
            ),
        }
    }
    if !watched_any {
        return Ok(());
    }
    loop {
        select! {
            recv(stop) -> _message => {
                break;
            }
            recv(event_rx) -> message => {
                let Ok(Ok(event)) = message else {
                    if message.is_err() {
                        break;
                    }
                    continue;
                };
                let mut pending: Vec<PathBuf> = Vec::new();
                let mut seen: HashSet<PathBuf> = HashSet::new();
                collect_watched_paths(
                    &config,
                    event.paths,
                    &mut pending,
                    &mut seen,
                    MAX_DIRTY_PATHS,
                );
                let deadline = Instant::now() + MAX_BATCH_WAIT;
                // Coalesce bursts of events (editors often write several files
                // for a single save), but always flush at a bounded deadline so
                // constant changes in ignored folders cannot grow this buffer
                // forever or starve updates.
                loop {
                    if stop.try_recv().is_ok() {
                        return Ok(());
                    }
                    if pending.len() >= MAX_DIRTY_PATHS {
                        break;
                    }
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match event_rx.recv_timeout(QUIET_PERIOD.min(remaining)) {
                        Ok(Ok(event)) => collect_watched_paths(
                            &config,
                            event.paths,
                            &mut pending,
                            &mut seen,
                            MAX_DIRTY_PATHS,
                        ),
                        Ok(Err(_)) => continue,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return Ok(()),
                    }
                    if stop.try_recv().is_ok() {
                        return Ok(());
                    }
                }
                if stop.try_recv().is_ok() {
                    return Ok(());
                }
                if pending.is_empty() {
                    continue;
                }
                let update = collect_updates(&config, &pending);
                if !update.is_empty() {
                    on_update(update);
                }
            }
        }
    }
    Ok(())
}

impl FileIndex {
    /// Return up to `limit` scored entries for a non-empty lowercase query.
    pub fn search(&self, query_lower: &str, limit: usize) -> Vec<(f32, &FileEntry)> {
        self.search_filtered(query_lower, limit, FileKindFilter::All)
    }

    /// Search the index with an optional file-kind filter.
    pub fn search_filtered(
        &self,
        query_lower: &str,
        limit: usize,
        filter: FileKindFilter,
    ) -> Vec<(f32, &FileEntry)> {
        if query_lower.trim().is_empty() || limit == 0 {
            return Vec::new();
        }
        // A match in the file name is far more relevant than one that only
        // appears in the directory part of the path.
        const REL_PATH_WEIGHT: f32 = 0.6;
        const PINYIN_WEIGHT: f32 = 0.85;
        const DIR_BONUS: f32 = 0.1;
        let query = query_lower.trim();
        let strong_floor = fuzzy::strong_minimum_score(query);
        let mut scratch = fuzzy::Scratch::default();
        let mut matches: Vec<(f32, &FileEntry)> = Vec::new();
        for entry in &self.entries {
            if filter == FileKindFilter::Media && !entry.is_media() {
                continue;
            }
            // Reject non-matches with a cheap subsequence scan before running
            // the dynamic program; most indexed files fail here immediately.
            let name_candidate = fuzzy::could_match_terms(query, &entry.name_lower);
            let rel_candidate = fuzzy::could_match_terms(query, &entry.rel_lower);
            let pinyin_candidate = query.is_ascii()
                && !entry.pinyin_lower.is_empty()
                && fuzzy::could_match_terms(query, &entry.pinyin_lower);
            if !name_candidate && !rel_candidate && !pinyin_candidate {
                continue;
            }
            let name_score = if name_candidate {
                scratch
                    .score_terms(query, &entry.name_lower)
                    .filter(|score| *score >= strong_floor)
            } else {
                None
            };
            let rel_score = if rel_candidate {
                scratch
                    .score_terms(query, &entry.rel_lower)
                    .filter(|score| *score >= strong_floor)
                    .map(|score| score * REL_PATH_WEIGHT)
            } else {
                None
            };
            let pinyin_score = if pinyin_candidate {
                scratch
                    .score_terms(query, &entry.pinyin_lower)
                    .filter(|score| *score >= strong_floor)
                    .map(|score| score * PINYIN_WEIGHT)
            } else {
                None
            };
            let score = match (name_score, rel_score, pinyin_score) {
                (Some(name), Some(rel), Some(pinyin)) => name.max(rel).max(pinyin),
                (Some(name), Some(rel), None) => name.max(rel),
                (Some(name), None, Some(pinyin)) => name.max(pinyin),
                (Some(name), None, None) => name,
                (None, Some(rel), Some(pinyin)) => rel.max(pinyin),
                (None, Some(rel), None) => rel,
                (None, None, Some(pinyin)) => pinyin,
                (None, None, None) => continue,
            };
            matches.push((score + if entry.is_dir { DIR_BONUS } else { 0.0 }, entry));
        }
        fn compare(
            (score_a, entry_a): &(f32, &FileEntry),
            (score_b, entry_b): &(f32, &FileEntry),
        ) -> std::cmp::Ordering {
            score_b
                .partial_cmp(score_a)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| entry_a.path.cmp(&entry_b.path))
        }
        if matches.len() > limit {
            // Only rank the best `limit` rows; a full sort of every matching
            // path dominated typing latency on large indexes.
            matches.select_nth_unstable_by(limit, compare);
            matches.truncate(limit);
        }
        matches.sort_by(compare);
        matches
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheEntry {
    p: String,
    #[serde(default)]
    r: String,
    #[serde(default)]
    y: String,
    d: bool,
    s: u64,
    m: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    truncated: bool,
    entries: Vec<CacheEntry>,
}

impl FileIndex {
    pub fn load_cache() -> Option<Self> {
        let text = fs::read_to_string(paths::file_index_cache()).ok()?;
        let cache: CacheFile = serde_json::from_str(&text).ok()?;
        if cache.version != CACHE_VERSION {
            return None;
        }
        let entries = cache
            .entries
            .into_iter()
            .map(|entry| {
                let path = PathBuf::from(&entry.p);
                let name_lower = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                let rel_lower = if entry.r.is_empty() {
                    name_lower.clone()
                } else {
                    entry.r
                };
                let pinyin_lower = if entry.y.is_empty() {
                    crate::pinyin::search_terms_lower(&name_lower)
                } else {
                    entry.y
                };
                FileEntry {
                    path,
                    name_lower,
                    rel_lower,
                    pinyin_lower,
                    is_dir: entry.d,
                    size: entry.s,
                    modified: entry.m,
                }
            })
            .collect();
        Some(FileIndex {
            entries,
            truncated: cache.truncated,
            ready: true,
        })
    }

    pub fn save_cache(&self) -> std::io::Result<()> {
        let cache = CacheFile {
            version: CACHE_VERSION,
            truncated: self.truncated,
            entries: self
                .entries
                .iter()
                .map(|entry| CacheEntry {
                    p: entry.path.to_string_lossy().into_owned(),
                    r: entry.rel_lower.clone(),
                    y: entry.pinyin_lower.clone(),
                    d: entry.is_dir,
                    s: entry.size,
                    m: entry.modified,
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&cache).map_err(std::io::Error::other)?;
        atomic_write(&paths::file_index_cache(), &bytes)
    }
}

/// Compress a home-directory path for display.
pub fn display_path(path: &Path) -> String {
    let home = paths::home_dir();
    if let Ok(rest) = path.strip_prefix(&home) {
        if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rest.display())
        }
    } else {
        path.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("kestrel-test-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builds_and_searches_bounded_index() {
        let root = temp_dir("index");
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::write(root.join("docs/Readme.md"), "hello").unwrap();
        fs::write(root.join(".hidden/secret.txt"), "secret").unwrap();
        fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();
        fs::write(root.join("notes.txt"), "notes").unwrap();

        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 100,
            max_depth: 4,
            include_hidden: false,
        };
        let index = build_index(&config, |_| {});
        assert!(index.ready);
        assert_eq!(
            index.entries.len(),
            3,
            "hidden and node_modules must be skipped"
        );
        let hits = index.search("readme", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].1.path.ends_with("Readme.md"));
        let hits = index.search("doc read", 10);
        assert_eq!(hits.len(), 1, "path fragments should match");
        assert!(index.search("secret", 10).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn filename_contiguous_match_ranks_above_path_scatter() {
        let entry = |path: &str, name: &str, rel: &str| FileEntry {
            path: PathBuf::from(path),
            name_lower: name.into(),
            rel_lower: rel.into(),
            pinyin_lower: String::new(),
            is_dir: false,
            size: 1,
            modified: 0,
        };
        let index = FileIndex {
            entries: vec![
                entry(
                    "/home/user/pictures/drafts/final.txt",
                    "final.txt",
                    "pictures/drafts/final.txt",
                ),
                entry(
                    "/home/user/Downloads/report.pdf",
                    "report.pdf",
                    "downloads/report.pdf",
                ),
                entry("/home/user/notes.pdf", "notes.pdf", "notes.pdf"),
                // Letters scattered inside a path word should not match at all.
                entry("/home/user/xapxdxfx.txt", "xapxdxfx.txt", "xapxdxfx.txt"),
            ],
            truncated: false,
            ready: true,
        };
        let hits = index.search("pdf", 10);
        assert_eq!(
            hits.first().map(|(_, entry)| entry.path.as_path()),
            Some(Path::new("/home/user/notes.pdf"))
        );
        let report = hits
            .iter()
            .position(|(_, entry)| entry.path.ends_with("report.pdf"))
            .expect("contiguous pdf in file name should match");
        if let Some(path_only) = hits
            .iter()
            .position(|(_, entry)| entry.path.ends_with("final.txt"))
        {
            assert!(
                report < path_only,
                "file name match must rank above path-only match"
            );
        }
        assert!(
            !hits
                .iter()
                .any(|(_, entry)| entry.path.ends_with("xapxdxfx.txt")),
            "scattered in-word letters should be rejected"
        );
    }

    #[test]
    fn entry_cap_is_enforced() {
        let root = temp_dir("cap");
        for index in 0..20 {
            fs::write(root.join(format!("file{index}.txt")), "x").unwrap();
        }
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 5,
            max_depth: 2,
            include_hidden: false,
        };
        let index = build_index(&config, |_| {});
        assert_eq!(index.entries.len(), 5);
        assert!(index.truncated);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn windows_shortcuts_are_not_indexed_as_files() {
        let root = temp_dir("shortcuts");
        fs::write(root.join("Example.lnk"), "x").unwrap();
        fs::write(root.join("Website.url"), "x").unwrap();
        fs::write(root.join("notes.txt"), "x").unwrap();
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 10,
            max_depth: 2,
            include_hidden: false,
        };
        let index = build_index(&config, |_| {});
        assert_eq!(index.entries.len(), 1);
        assert!(index.entries[0].path.ends_with("notes.txt"));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_app_bundles_are_indexed_without_contents() {
        let root = temp_dir("mac-app");
        fs::create_dir_all(root.join("Demo.app/Contents")).unwrap();
        fs::write(root.join("Demo.app/Contents/Info.plist"), "x").unwrap();
        fs::write(root.join("notes.txt"), "x").unwrap();
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 100,
            max_depth: 4,
            include_hidden: false,
        };
        let index = build_index(&config, |_| {});
        assert!(index
            .entries
            .iter()
            .any(|entry| entry.path.ends_with("Demo.app")));
        assert!(!index
            .entries
            .iter()
            .any(|entry| entry.path.to_string_lossy().contains("Contents")));
        assert!(index
            .entries
            .iter()
            .any(|entry| entry.path.ends_with("notes.txt")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incremental_updates_add_remove_and_follow_directories() {
        let root = temp_dir("incremental");
        fs::write(root.join("first.txt"), "x").unwrap();
        fs::write(root.join("微信.txt"), "x").unwrap();
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 100,
            max_depth: 4,
            include_hidden: false,
        };
        let mut index = build_index(&config, |_| {});
        assert!(index
            .search("wx", 10)
            .iter()
            .any(|(_, entry)| entry.path.ends_with("微信.txt")));
        assert!(
            index
                .search("weixin", 10)
                .iter()
                .any(|(_, entry)| entry.path.ends_with("微信.txt")),
            "full pinyin should also find Chinese file names"
        );

        fs::write(root.join("second.txt"), "y").unwrap();
        let update = collect_updates(&config, &[root.join("second.txt")]);
        assert!(index.apply_update(&update));
        assert!(index.search("second", 10).len() == 1);

        fs::remove_file(root.join("first.txt")).unwrap();
        let update = collect_updates(&config, &[root.join("first.txt")]);
        assert!(index.apply_update(&update));
        assert!(index.search("first", 10).is_empty());

        fs::create_dir_all(root.join("folder/sub")).unwrap();
        fs::write(root.join("folder/sub/deep.txt"), "z").unwrap();
        let update = collect_updates(&config, &[root.join("folder")]);
        assert!(index.apply_update(&update));
        assert!(index.search("deep", 10).len() == 1);

        fs::remove_dir_all(root.join("folder")).unwrap();
        let update = collect_updates(&config, &[root.join("folder")]);
        assert!(index.apply_update(&update));
        assert!(index.search("deep", 10).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn watcher_filter_drops_ignored_and_out_of_depth_paths() {
        let root = temp_dir("watch-filter");
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 100,
            max_depth: 3,
            include_hidden: false,
        };
        assert!(watcher_path_relevant(&config, &root.join("docs/note.txt")));
        let hidden = root.join(".hidden/secret.txt");
        assert!(!watcher_path_relevant(&config, &hidden));
        let build = root.join("node_modules/pkg/index.js");
        assert!(!watcher_path_relevant(&config, &build));
        let skipped = root.join("target/out.bin");
        assert!(!watcher_path_relevant(&config, &skipped));
        let deep = root.join("a/b/c/d.txt");
        assert!(!watcher_path_relevant(&config, &deep));
        assert!(!watcher_path_relevant(
            &config,
            Path::new("/definitely/outside")
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incremental_removal_matches_nested_paths() {
        let root = temp_dir("remove-nested");
        fs::create_dir_all(root.join("folder/sub")).unwrap();
        fs::write(root.join("folder/sub/deep.txt"), "z").unwrap();
        let config = IndexConfig {
            roots: vec![root.clone()],
            max_entries: 100,
            max_depth: 4,
            include_hidden: false,
        };
        let mut index = build_index(&config, |_| {});
        let folder = root.join("folder");
        let update = IncrementalUpdate {
            removals: vec![folder.clone()],
            ..Default::default()
        };
        assert!(index.apply_update(&update));
        let still_present = index.entries.iter().any(|e| e.path.starts_with(&folder));
        assert!(!still_present);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn media_filter_only_returns_media_files() {
        let entry = |name: &str, is_dir: bool| FileEntry {
            path: PathBuf::from("/home/user").join(name),
            name_lower: name.to_lowercase(),
            rel_lower: name.to_lowercase(),
            pinyin_lower: String::new(),
            is_dir,
            size: 1,
            modified: 0,
        };
        let index = FileIndex {
            entries: vec![
                entry("holiday.mp4", false),
                entry("holiday.jpg", false),
                entry("holiday.flac", false),
                entry("holiday.pdf", false),
                entry("holiday.txt", false),
                entry("holiday.png", true),
            ],
            truncated: false,
            ready: true,
        };
        let media: Vec<&str> = index
            .search_filtered("holiday", 10, FileKindFilter::Media)
            .into_iter()
            .map(|(_, entry)| entry.name_lower.as_str())
            .collect();
        assert_eq!(media.len(), 3);
        assert!(media.contains(&"holiday.mp4"));
        assert!(media.contains(&"holiday.jpg"));
        assert!(media.contains(&"holiday.flac"));
        assert!(!media.contains(&"holiday.pdf"));
        assert!(!media.contains(&"holiday.png"));
        assert_eq!(index.search("holiday", 10).len(), 6);
    }
}
