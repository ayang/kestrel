use serde::{Deserialize, Serialize};
use std::fs;

use crate::platform::paths;
use crate::util::atomic_write;

const DEFAULT_CLIPBOARD_KEYWORD: &str = "clip";

fn default_clipboard_aliases() -> Vec<String> {
    vec!["cb".into(), "clipboard".into()]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebSearch {
    pub keyword: String,
    pub name: String,
    /// Query template. `{query}` is replaced with the percent-encoded search terms.
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    #[serde(default)]
    pub keyword: String,
    pub content: String,
}

fn default_true() -> bool {
    true
}

fn default_hotkey() -> String {
    // Alt+Space is a familiar launcher shortcut and avoids Ctrl+Space, which
    // many input methods use to switch languages.
    "Alt+Space".to_string()
}

fn default_web_searches() -> Vec<WebSearch> {
    vec![
        WebSearch {
            keyword: "g".into(),
            name: "Google".into(),
            url: "https://www.google.com/search?q={query}".into(),
            enabled: true,
        },
        WebSearch {
            keyword: "ddg".into(),
            name: "DuckDuckGo".into(),
            url: "https://duckduckgo.com/?q={query}".into(),
            enabled: true,
        },
        WebSearch {
            keyword: "w".into(),
            name: "Wikipedia".into(),
            url: "https://en.wikipedia.org/w/index.php?search={query}".into(),
            enabled: true,
        },
        WebSearch {
            keyword: "gh".into(),
            name: "GitHub".into(),
            url: "https://github.com/search?q={query}".into(),
            enabled: true,
        },
        WebSearch {
            keyword: "yt".into(),
            name: "YouTube".into(),
            url: "https://www.youtube.com/results?search_query={query}".into(),
            enabled: true,
        },
    ]
}

fn default_fallbacks() -> Vec<String> {
    vec!["g".into(), "w".into(), "ddg".into()]
}

/// User configuration. All fields have defaults so older config files keep working.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub dark_mode: bool,
    /// One of: amber, teal, blue, rose, violet, lime.
    pub accent: String,
    /// Window panel opacity, 0.65..=1.0.
    pub opacity: f32,
    pub show_web_fallbacks: bool,
    pub fallback_searches: Vec<String>,
    pub web_searches: Vec<WebSearch>,
    pub file_index_enabled: bool,
    pub file_roots: Vec<String>,
    pub file_index_max: usize,
    pub file_index_depth: usize,
    pub include_hidden_files: bool,
    pub clipboard_enabled: bool,
    pub clipboard_limit: usize,
    pub clipboard_retention_days: u32,
    pub snippets: Vec<Snippet>,
    pub max_results: usize,
    pub usage_ranking: bool,
    pub hide_on_blur: bool,
    pub clipboard_keyword: String,
    pub clipboard_aliases: Vec<String>,
    pub snippet_keyword: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey(),
            dark_mode: true,
            accent: "amber".into(),
            opacity: 0.97,
            show_web_fallbacks: true,
            fallback_searches: default_fallbacks(),
            web_searches: default_web_searches(),
            file_index_enabled: true,
            file_roots: Vec::new(),
            file_index_max: 120_000,
            file_index_depth: 8,
            include_hidden_files: false,
            clipboard_enabled: false,
            clipboard_limit: 200,
            clipboard_retention_days: 7,
            snippets: Vec::new(),
            max_results: 60,
            usage_ranking: true,
            hide_on_blur: false,
            clipboard_keyword: DEFAULT_CLIPBOARD_KEYWORD.into(),
            clipboard_aliases: default_clipboard_aliases(),
            snippet_keyword: "snip".into(),
        }
    }
}

impl Config {
    /// Clamp values that came from a hand-edited or old config file.
    pub fn sanitize(&mut self) {
        self.opacity = self.opacity.clamp(0.60, 1.0);
        self.max_results = self.max_results.clamp(10, 200);
        self.file_index_max = self.file_index_max.clamp(1_000, 1_000_000);
        self.file_index_depth = self.file_index_depth.clamp(1, 24);
        self.clipboard_limit = self.clipboard_limit.clamp(10, 5_000);
        self.clipboard_retention_days = self.clipboard_retention_days.clamp(0, 3650);
        if self.clipboard_limit == 0 {
            self.clipboard_limit = 200;
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = default_hotkey();
        }
        self.clipboard_keyword = self.clipboard_keyword.trim().to_string();
        if self.clipboard_keyword.is_empty() {
            self.clipboard_keyword = DEFAULT_CLIPBOARD_KEYWORD.into();
        }
        // Migrate the previous default "clipboard" to the shorter primary
        // keyword while keeping "clipboard" and "cb" as aliases.
        if self.clipboard_keyword.eq_ignore_ascii_case("clipboard")
            && self.clipboard_aliases == default_clipboard_aliases()
        {
            self.clipboard_keyword = DEFAULT_CLIPBOARD_KEYWORD.into();
        }
        let mut seen_keywords = std::collections::HashSet::new();
        seen_keywords.insert(self.clipboard_keyword.to_lowercase());
        self.clipboard_aliases = self
            .clipboard_aliases
            .iter()
            .filter_map(|alias| {
                let alias = alias.trim();
                if alias.is_empty() || !seen_keywords.insert(alias.to_lowercase()) {
                    None
                } else {
                    Some(alias.to_string())
                }
            })
            .collect();
        if self.snippet_keyword.trim().is_empty() {
            self.snippet_keyword = "snip".into();
        }
        let known_accent = ["amber", "teal", "blue", "rose", "violet", "lime"];
        if !known_accent.contains(&self.accent.as_str()) {
            self.accent = "amber".into();
        }
        // Keep at most one search per keyword and drop incomplete entries.
        let mut seen = std::collections::HashSet::new();
        self.web_searches.retain(|search| {
            !search.keyword.trim().is_empty()
                && !search.url.trim().is_empty()
                && !search.name.trim().is_empty()
                && seen.insert(search.keyword.to_lowercase())
        });
        if self.web_searches.is_empty() {
            self.web_searches = default_web_searches();
        }
    }

    pub fn load() -> Self {
        let path = paths::config_file();
        match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(mut config) => {
                    config.sanitize();
                    config
                }
                Err(error) => {
                    eprintln!(
                        "kestrel: could not parse {}: {error}; using defaults",
                        path.display()
                    );
                    Config::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(error) => {
                eprintln!(
                    "kestrel: could not read {}: {error}; using defaults",
                    path.display()
                );
                Config::default()
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        atomic_write(&paths::config_file(), &bytes)
    }

    pub fn clipboard_keywords(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut keywords = Vec::new();
        for keyword in std::iter::once(&self.clipboard_keyword).chain(self.clipboard_aliases.iter())
        {
            let keyword = keyword.trim();
            if !keyword.is_empty() && seen.insert(keyword.to_lowercase()) {
                keywords.push(keyword.to_string());
            }
        }
        if keywords.is_empty() {
            keywords.push(DEFAULT_CLIPBOARD_KEYWORD.to_string());
        }
        keywords
    }

    pub fn search_by_keyword(&self, keyword: &str) -> Option<&WebSearch> {
        self.web_searches
            .iter()
            .find(|search| search.enabled && search.keyword.eq_ignore_ascii_case(keyword))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let config = Config::default();
        assert!(config
            .web_searches
            .iter()
            .any(|search| search.keyword == "g"));
        assert!(
            !config.clipboard_enabled,
            "clipboard history must be opt-in"
        );
        assert!((0.6..=1.0).contains(&config.opacity));
    }

    #[test]
    fn sanitize_repairs_bad_values() {
        let mut config = Config {
            opacity: 9.0,
            file_index_max: 0,
            accent: "not-a-color".into(),
            hotkey: String::new(),
            ..Default::default()
        };
        config.sanitize();
        assert_eq!(config.opacity, 1.0);
        assert_eq!(config.file_index_max, 1_000);
        assert_eq!(config.accent, "amber");
        assert!(!config.hotkey.is_empty());
    }

    #[test]
    fn clipboard_keywords_support_short_default_and_legacy_alias() {
        let config = Config::default();
        assert_eq!(
            config.clipboard_keywords(),
            vec![
                "clip".to_string(),
                "cb".to_string(),
                "clipboard".to_string()
            ]
        );

        let mut legacy: Config =
            serde_json::from_str(r#"{"clipboard_keyword":"clipboard"}"#).unwrap();
        legacy.sanitize();
        assert_eq!(legacy.clipboard_keyword, "clip");
        let keywords = legacy.clipboard_keywords();
        for expected in ["clipboard", "clip", "cb"] {
            assert!(
                keywords.iter().any(|keyword| keyword == expected),
                "missing {expected} in {keywords:?}"
            );
        }

        let mut custom = Config {
            clipboard_keyword: "  CB  ".into(),
            clipboard_aliases: vec!["cb2".into(), "".into(), "CB".into(), "cl".into()],
            ..Default::default()
        };
        custom.sanitize();
        assert_eq!(custom.clipboard_keyword, "CB");
        assert_eq!(
            custom.clipboard_aliases,
            vec!["cb2".to_string(), "cl".to_string()]
        );
    }

    #[test]
    fn config_round_trips() {
        let mut config = Config::default();
        config.snippets.push(Snippet {
            name: "Signature".into(),
            keyword: "sig".into(),
            content: "hello".into(),
        });
        let json = serde_json::to_string(&config).unwrap();
        let decoded: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.snippets, config.snippets);
        assert_eq!(decoded.hotkey, config.hotkey);
    }
}
