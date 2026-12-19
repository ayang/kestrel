//! Inline (ghost) completions for trigger keywords and extension arguments.
//!
//! Completions are rendered as faint suffix text inside the search field and
//! accepted/cycled with Tab, so they never insert extra rows into the result
//! list. Sources are user aliases, enabled extension command keywords,
//! extension argument `completions`, and the built-in inline tools.

use std::collections::HashSet;

use crate::config::Config;
use crate::extensions::{ExtensionManager, ExtensionQuery};

/// Keyword templates for the built-in inline tools.
pub const TOOL_CANDIDATES: &[&str] = &[
    "days until ",
    "days since ",
    "days between ",
    "unix ",
    "timestamp ",
    "base64 encode ",
    "base64 decode ",
    "sha256 ",
    "rgb(",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionMatch {
    /// Full query text inserted when the completion is accepted.
    pub full: String,
    /// The not-yet-typed suffix rendered as ghost text.
    pub suffix: String,
}

/// Return inline completions for the current query, best first. Every match
/// extends the query (the query is a case-insensitive prefix of `full`).
pub fn matches(query: &str, config: &Config, extensions: &ExtensionManager) -> Vec<CompletionMatch> {
    if query.is_empty() || query.starts_with('>') {
        return Vec::new();
    }
    let mut candidates: Vec<String> = Vec::new();

    // User-defined aliases.
    for alias in &config.aliases {
        push_keyword(&mut candidates, &alias.keyword);
    }

    // Enabled extension command keywords and multi-command menu keywords.
    for extension in &extensions.extensions {
        if !extensions.is_enabled(&extension.id) {
            continue;
        }
        if extension.commands.len() > 1 {
            for keyword in &extension.keywords {
                push_keyword(&mut candidates, keyword);
            }
        }
        for command in &extension.commands {
            for keyword in extension.command_keywords(command) {
                push_keyword(&mut candidates, &keyword);
            }
        }
    }

    // Argument completions for the currently matched extension command. Only
    // prefix matches can be rendered as a suffix, so fuzzy-only matches are
    // intentionally left to the result list/command execution.
    if let Some(ExtensionQuery::Command {
        command,
        args,
        keyword,
        ..
    }) = extensions.match_query(query)
    {
        let args_lower = args.trim_start().to_lowercase();
        for completion in &command.completions {
            if completion.to_lowercase().starts_with(&args_lower) {
                let full = format!("{} {}", keyword.trim_end(), completion);
                if full.chars().count() > query.chars().count() {
                    candidates.push(full);
                }
            }
        }
    }

    // Built-in inline tools.
    for tool in TOOL_CANDIDATES {
        candidates.push((*tool).to_string());
    }

    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    for candidate in candidates {
        let identity = candidate.to_lowercase();
        if !seen.insert(identity) {
            continue;
        }
        if let Some(suffix) = prefix_suffix(&candidate, query) {
            matches.push(CompletionMatch {
                full: candidate,
                suffix,
            });
        }
    }
    matches
}

fn push_keyword(candidates: &mut Vec<String>, keyword: &str) {
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return;
    }
    candidates.push(format!("{keyword} "));
}

fn prefix_suffix(candidate: &str, query: &str) -> Option<String> {
    if query.is_empty() {
        return None;
    }
    let query_chars: Vec<char> = query.chars().collect();
    let candidate_chars: Vec<char> = candidate.chars().collect();
    if candidate_chars.len() <= query_chars.len() {
        return None;
    }
    for (typed, expected) in query_chars.iter().zip(candidate_chars.iter()) {
        if !same_char(*typed, *expected) {
            return None;
        }
    }
    Some(candidate_chars[query_chars.len()..].iter().collect())
}

fn same_char(a: char, b: char) -> bool {
    a == b
        || a.to_ascii_lowercase() == b.to_ascii_lowercase()
        || a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_extension_manager() -> (ExtensionManager, std::path::PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "kestrel-complete-{}-{nanos}",
            std::process::id()
        ));
        let ext_dir = dir.join("text-tools");
        std::fs::create_dir_all(&ext_dir).unwrap();
        std::fs::write(ext_dir.join("main.js"), "function run() {}").unwrap();
        let manifest = serde_json::json!({
            "schema": 1,
            "id": "dev.kestrel.text-tools",
            "name": "Text Tools",
            "keywords": ["text"],
            "permissions": [],
            "main": "main.js",
            "commands": [
                {
                    "id": "upper",
                    "name": "Upper",
                    "keywords": ["text upper"],
                    "input": "required",
                    "handler": "run",
                    "completions": ["hello", "help", "world"]
                },
                {
                    "id": "reverse",
                    "name": "Reverse",
                    "keywords": ["text reverse"],
                    "input": "required",
                    "handler": "run"
                }
            ]
        });
        std::fs::write(
            ext_dir.join("extension.json"),
            serde_json::to_string(&manifest).unwrap(),
        )
        .unwrap();
        let manager = ExtensionManager::load_from_dir(&dir);
        (manager, dir)
    }

    #[test]
    fn completes_inline_tool_keywords() {
        let config = Config::default();
        let extensions = ExtensionManager::default();
        let hits = matches("base64 e", &config, &extensions);
        assert_eq!(hits[0].full, "base64 encode ");
        assert_eq!(hits[0].suffix, "ncode ");
        let hits = matches("sha2", &config, &extensions);
        assert!(hits
            .iter()
            .any(|item| item.full == "sha256 " && item.suffix == "56 "));
        assert!(matches("days until 2027", &config, &extensions).is_empty());
    }

    #[test]
    fn completes_alias_keywords() {
        let mut config = Config::default();
        config.aliases.push(crate::config::Alias {
            name: "Wiki".into(),
            keyword: "wk".into(),
            action: crate::config::ShortcutAction::Url {
                url: "https://example.com/?q={query}".into(),
            },
        });
        let extensions = ExtensionManager::default();
        let hits = matches("w", &config, &extensions);
        assert!(hits.iter().any(|item| item.full == "wk "));
        let hits = matches("wk", &config, &extensions);
        assert_eq!(hits[0].full, "wk ");
        assert_eq!(hits[0].suffix, " ");
    }

    #[test]
    fn completes_extension_keywords_and_arguments() {
        let (extensions, dir) = temp_extension_manager();
        let config = Config::default();
        let hits = matches("te", &config, &extensions);
        assert_eq!(hits[0].full, "text ");
        let hits = matches("text u", &config, &extensions);
        assert!(
            hits.iter().any(|item| item.full == "text upper "),
            "{hits:?}"
        );
        let hits = matches("text upper ", &config, &extensions);
        let fulls: Vec<&str> = hits.iter().map(|item| item.full.as_str()).collect();
        assert!(fulls.contains(&"text upper hello"), "{fulls:?}");
        assert!(fulls.contains(&"text upper help"), "{fulls:?}");
        assert!(fulls.contains(&"text upper world"), "{fulls:?}");
        let hits = matches("text upper h", &config, &extensions);
        let fulls: Vec<&str> = hits.iter().map(|item| item.full.as_str()).collect();
        assert!(fulls.contains(&"text upper hello"), "{fulls:?}");
        assert!(fulls.contains(&"text upper help"), "{fulls:?}");
        assert!(!fulls.contains(&"text upper world"), "{fulls:?}");
        assert!(matches("text upper hello", &config, &extensions).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_query_that_is_not_a_prefix() {
        let config = Config::default();
        let extensions = ExtensionManager::default();
        assert!(matches("2+2", &config, &extensions).is_empty());
        assert!(matches("", &config, &extensions).is_empty());
    }
}