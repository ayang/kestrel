use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::platform::paths;
use crate::util::{atomic_write, truncate_bytes};

const MAX_CLIP_BYTES: usize = 200_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Clip {
    pub text: String,
    #[serde(default)]
    pub copied_at: u64,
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
        self.items.retain(|clip| clip.text != text);
        self.items.insert(
            0,
            Clip {
                text,
                copied_at: now,
            },
        );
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
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Start the background clipboard watcher. It only touches the clipboard while
/// `enabled` is true, and never blocks the UI thread.
pub fn spawn_monitor(
    enabled: Arc<AtomicBool>,
    wake: Wake,
) -> (JoinHandle<()>, crossbeam_channel::Receiver<String>) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let handle = thread::Builder::new()
        .name("kestrel-clipboard".into())
        .spawn(move || {
            let mut clipboard: Option<arboard::Clipboard> = None;
            let mut last_seen: Option<String> = None;
            loop {
                if !enabled.load(Ordering::Relaxed) {
                    last_seen = None;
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
                            if !text.is_empty() && last_seen.as_deref() != Some(text.as_str()) {
                                last_seen = Some(text.clone());
                                let _ = tx.send(text);
                                wake();
                            }
                        }
                        Err(_) => {
                            // The clipboard may hold an image or be owned by another
                            // process. Nothing to record; retry on the next tick.
                        }
                    }
                }
                thread::sleep(Duration::from_millis(300));
            }
        })
        .expect("spawn clipboard monitor");
    (handle, rx)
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
}
