//! Bounded, background-friendly home directory index for file search.
//!
//! The index deliberately avoids hidden folders and common build/vendor
//! directories, caps the number of entries, and never follows symlinks. It is
//! cached as JSON so subsequent launches become searchable immediately while a
//! background refresh runs.

use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fuzzy;
use crate::platform::paths;
use crate::util::{atomic_write, expand_tilde};

const CACHE_VERSION: u32 = 2;

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name_lower: String,
    /// Path relative to the search root, lowercase. This is what the matcher
    /// scores for path-like queries.
    pub rel_lower: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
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
    ) || lower.ends_with(".app")
        || lower.ends_with(".framework")
        || lower.ends_with(".bundle")
}

#[cfg(windows)]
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
                index.entries.push(FileEntry {
                    path: path.clone(),
                    name_lower: name.to_lowercase(),
                    rel_lower,
                    is_dir,
                    size,
                    modified,
                });
                if is_dir {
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

impl FileIndex {
    /// Return up to `limit` scored entries for a non-empty lowercase query.
    pub fn search(&self, query_lower: &str, limit: usize) -> Vec<(f32, &FileEntry)> {
        if query_lower.trim().is_empty() || limit == 0 {
            return Vec::new();
        }
        let query = query_lower.trim();
        let mut scratch = fuzzy::Scratch::default();
        let mut matches: Vec<(f32, &FileEntry)> = Vec::new();
        for entry in &self.entries {
            // Reject non-matches with a cheap subsequence scan before running
            // the dynamic program; most indexed files fail here immediately.
            let name_candidate = fuzzy::could_match_terms(query, &entry.name_lower);
            let rel_candidate = fuzzy::could_match_terms(query, &entry.rel_lower);
            if !name_candidate && !rel_candidate {
                continue;
            }
            let name_score = if name_candidate {
                scratch.score_terms(query, &entry.name_lower)
            } else {
                None
            };
            let rel_score = if rel_candidate {
                scratch.score_terms(query, &entry.rel_lower)
            } else {
                None
            };
            let score = match (name_score, rel_score) {
                (Some(name), Some(rel)) => (name + 1.5).max(rel * 0.75),
                (Some(name), None) => name + 1.5,
                (None, Some(rel)) => rel * 0.75,
                (None, None) => continue,
            };
            matches.push((score + if entry.is_dir { 0.1 } else { 0.0 }, entry));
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
                FileEntry {
                    path,
                    name_lower,
                    rel_lower,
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
}
