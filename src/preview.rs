//! Quick preview data for files, folders and images. Pure library code that
//! performs bounded reads so opening a large file never blocks on its full size.

use std::fs;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::util::{human_age, human_bytes, truncate_chars};

const PREVIEW_BYTES: usize = 12_000;
const PREVIEW_CHARS: usize = 4_000;
const DIRECTORY_ENTRIES: usize = 40;

#[derive(Clone, Debug)]
pub enum PreviewKind {
    Text {
        content: String,
        truncated: bool,
    },
    Image {
        width: u32,
        height: u32,
    },
    Directory {
        entries: Vec<String>,
        total: usize,
    },
    Binary,
}

#[derive(Clone, Debug)]
pub struct PreviewData {
    pub path: PathBuf,
    pub title: String,
    pub meta: String,
    pub kind: PreviewKind,
}

pub fn load(path: &Path) -> PreviewData {
    let title = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.display().to_string());
    let metadata = fs::metadata(path).ok();
    let size = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
    let modified = metadata
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let mut meta_parts = Vec::new();
    if metadata.as_ref().is_some_and(|meta| meta.is_dir()) {
        meta_parts.push("Folder".to_string());
    } else {
        meta_parts.push(human_bytes(size));
    }
    if modified > 0 {
        meta_parts.push(format!("edited {}", human_age(modified)));
    }
    let kind = if metadata.as_ref().is_some_and(|meta| meta.is_dir()) {
        directory_preview(path)
    } else if let Some((width, height)) = image_dimensions(path) {
        PreviewKind::Image { width, height }
    } else if let Some((content, truncated)) = read_text_preview(path) {
        PreviewKind::Text { content, truncated }
    } else {
        PreviewKind::Binary
    };
    PreviewData {
        path: path.to_path_buf(),
        title,
        meta: meta_parts.join(" · "),
        kind,
    }
}

fn image_dimensions(path: &Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

fn directory_preview(path: &Path) -> PreviewKind {
    let Ok(read_dir) = fs::read_dir(path) else {
        return PreviewKind::Directory {
            entries: vec!["(cannot read directory)".to_string()],
            total: 0,
        };
    };
    let mut entries = Vec::new();
    let mut total = 0usize;
    for entry in read_dir.flatten() {
        total += 1;
        if entries.len() < DIRECTORY_ENTRIES {
            let name = entry.file_name().to_string_lossy().into_owned();
            let suffix = if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                "/"
            } else {
                ""
            };
            entries.push(format!("{name}{suffix}"));
        }
    }
    entries.sort_by_key(|name| name.to_lowercase());
    PreviewKind::Directory { entries, total }
}

fn read_text_preview(path: &Path) -> Option<(String, bool)> {
    let mut file = File::open(path).ok()?;
    let mut buffer = vec![0u8; PREVIEW_BYTES];
    let read = file.read(&mut buffer).ok()?;
    buffer.truncate(read);
    if buffer.is_empty() {
        return Some((String::new(), false));
    }
    // NUL bytes strongly suggest binary data. Allow UTF-16 BOMs to be treated
    // as text only when decoding succeeds as UTF-8 first.
    if buffer.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(&buffer) {
        Ok(text) => text,
        Err(error) => {
            let valid = error.valid_up_to();
            if valid < 4 && buffer.len() > valid {
                return None;
            }
            std::str::from_utf8(&buffer[..valid]).ok()?
        }
    };
    let truncated = read == PREVIEW_BYTES || text.chars().count() > PREVIEW_CHARS;
    let content: String = text.chars().take(PREVIEW_CHARS).collect();
    Some((content, truncated))
}

/// A short one-line summary used when previews are shown in status messages.
pub fn summary(data: &PreviewData) -> String {
    match &data.kind {
        PreviewKind::Text { content, .. } => {
            let first = content
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            truncate_chars(first.trim(), 80)
        }
        PreviewKind::Image { width, height } => format!("Image {width}×{height}"),
        PreviewKind::Directory { total, .. } => format!(
            "{total} item{}",
            if *total == 1 { "" } else { "s" }
        ),
        PreviewKind::Binary => "Binary file".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_text_and_detects_binary() {
        let dir = std::env::temp_dir().join(format!("kestrel-preview-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let text = dir.join("note.txt");
        fs::write(&text, "hello preview\nsecond line").unwrap();
        let data = load(&text);
        match data.kind {
            PreviewKind::Text { content, truncated } => {
                assert!(content.contains("hello preview"));
                assert!(!truncated);
            }
            other => panic!("expected text preview, got {other:?}"),
        }
        let binary = dir.join("blob.bin");
        fs::write(&binary, [0u8, 1, 2, 3, 0, 255]).unwrap();
        assert!(matches!(load(&binary).kind, PreviewKind::Binary));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_preview_lists_sorted_entries() {
        let dir = std::env::temp_dir().join(format!("kestrel-preview-dir-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("b.txt"), "b").unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        let data = load(&dir);
        match data.kind {
            PreviewKind::Directory { entries, total } => {
                assert_eq!(total, 3);
                assert!(entries.iter().any(|entry| entry == "sub/"));
                let a = entries.iter().position(|entry| entry == "a.txt").unwrap();
                let b = entries.iter().position(|entry| entry == "b.txt").unwrap();
                assert!(a < b);
            }
            other => panic!("expected directory preview, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
