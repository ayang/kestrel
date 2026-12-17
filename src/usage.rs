use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;

use crate::platform::paths;
use crate::util::{atomic_write, now_unix};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageEntry {
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub last_used: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageStore {
    #[serde(default)]
    pub entries: HashMap<String, UsageEntry>,
}

impl UsageStore {
    pub fn load() -> Self {
        let path = paths::usage_file();
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        atomic_write(&paths::usage_file(), &bytes)
    }

    pub fn record(&mut self, id: &str) {
        let entry = self.entries.entry(id.to_string()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last_used = now_unix();
    }

    /// Ranking bonus for a result. Small enough that a strong fuzzy match still
    /// wins, large enough that frequently used apps rise to the top.
    pub fn boost(&self, id: &str) -> f32 {
        let Some(entry) = self.entries.get(id) else {
            return 0.0;
        };
        if entry.count == 0 {
            return 0.0;
        }
        let frequency = ((entry.count as f32) + 1.0).ln() * 1.7;
        let age = now_unix().saturating_sub(entry.last_used);
        let recency = if age < 300 {
            2.0
        } else if age < 3_600 {
            1.2
        } else if age < 86_400 {
            0.6
        } else if age < 604_800 {
            0.25
        } else {
            0.0
        };
        frequency + recency
    }

    /// "Most used" ordering for the empty-query state.
    pub fn usage_order(&self, id: &str) -> (u64, u64) {
        self.entries
            .get(id)
            .map(|entry| (entry.count, entry.last_used))
            .unwrap_or((0, 0))
    }

    pub fn prune(&mut self, keep: usize) {
        if self.entries.len() <= keep {
            return;
        }
        let mut ids: Vec<(String, u64)> = self
            .entries
            .iter()
            .map(|(id, entry)| (id.clone(), entry.last_used))
            .collect();
        ids.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        for (id, _) in ids.into_iter().skip(keep) {
            self.entries.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_increases_boost() {
        let mut store = UsageStore::default();
        assert_eq!(store.boost("x"), 0.0);
        store.record("x");
        assert!(store.boost("x") > 0.0);
        let one = store.boost("x");
        for _ in 0..10 {
            store.record("x");
        }
        assert!(store.boost("x") > one);
    }

    #[test]
    fn prune_keeps_recent() {
        let mut store = UsageStore::default();
        for index in 0..10 {
            store.entries.insert(
                format!("id{index}"),
                UsageEntry {
                    count: 1,
                    last_used: index,
                },
            );
        }
        store.prune(3);
        assert_eq!(store.entries.len(), 3);
        assert!(store.entries.contains_key("id9"));
        assert!(!store.entries.contains_key("id0"));
    }
}
