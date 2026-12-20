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

/// A saved target used by favorites and keyword aliases. `{query}` in string
/// fields is replaced with the text typed after the alias keyword.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShortcutAction {
    App {
        name: String,
    },
    Path {
        path: String,
    },
    Url {
        url: String,
    },
    Copy {
        text: String,
    },
    Shell {
        command: String,
    },
    Launch {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
    },
    Extension {
        extension_id: String,
        command_id: String,
        #[serde(default)]
        args: String,
        #[serde(default)]
        keyword: String,
    },
}

impl ShortcutAction {
    pub fn is_blank(&self) -> bool {
        match self {
            ShortcutAction::App { name } => name.trim().is_empty(),
            ShortcutAction::Path { path } => path.trim().is_empty(),
            ShortcutAction::Url { url } => url.trim().is_empty(),
            ShortcutAction::Copy { text } => text.is_empty(),
            ShortcutAction::Shell { command } => command.trim().is_empty(),
            ShortcutAction::Launch { program, .. } => program.trim().is_empty(),
            ShortcutAction::Extension {
                extension_id,
                command_id,
                ..
            } => extension_id.trim().is_empty() || command_id.trim().is_empty(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    pub keyword: String,
    pub action: ShortcutAction,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Favorite {
    /// Stable result id used to detect whether an item is already pinned.
    #[serde(default)]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    pub action: ShortcutAction,
}

fn default_true() -> bool {
    true
}

fn default_hotkey() -> String {
    // Alt/Option+Space is a familiar launcher shortcut and avoids Ctrl+Space
    // (used by many input methods) and Cmd+Space (macOS Spotlight).
    if cfg!(target_os = "macos") {
        "Option+Space".to_string()
    } else {
        "Alt+Space".to_string()
    }
}

/// Useful out-of-the-box aliases. Everything goes through the normal alias
/// editor, so users can change or remove any of them.
pub fn default_aliases() -> Vec<Alias> {
    let url = |name: &str, keyword: &str, url: &str| Alias {
        name: name.to_string(),
        keyword: keyword.to_string(),
        action: ShortcutAction::Url {
            url: url.to_string(),
        },
    };
    let path = |name: &str, keyword: &str, path: &str| Alias {
        name: name.to_string(),
        keyword: keyword.to_string(),
        action: ShortcutAction::Path {
            path: path.to_string(),
        },
    };
    vec![
        url("Google", "g", "https://www.google.com/search?q={query}"),
        url("DuckDuckGo", "ddg", "https://duckduckgo.com/?q={query}"),
        url(
            "Wikipedia",
            "w",
            "https://en.wikipedia.org/w/index.php?search={query}",
        ),
        url("GitHub", "gh", "https://github.com/search?q={query}"),
        url(
            "YouTube",
            "yt",
            "https://www.youtube.com/results?search_query={query}",
        ),
        url("DeepSeek", "ds", "https://chat.deepseek.com/"),
        url("ChatGPT", "gpt", "https://chatgpt.com/"),
        url("Doubao", "db", "https://www.doubao.com/chat/"),
        url("Qwen", "qw", "https://chat.qwen.ai/"),
        path("Documents", "docs", "~/Documents"),
        path("Downloads", "dl", "~/Downloads"),
    ]
}

/// User configuration. All fields have defaults so older config files keep working.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub dark_mode: bool,
    /// UI language: "en" or "zh-CN".
    pub language: String,
    /// One of: amber, teal, blue, rose, violet, lime.
    pub accent: String,
    /// Window panel opacity, 0.65..=1.0.
    pub opacity: f32,
    /// Legacy web searches from older config files; migrated to aliases.
    #[serde(default, skip_serializing)]
    pub web_searches: Vec<WebSearch>,
    pub file_index_enabled: bool,
    pub file_roots: Vec<String>,
    pub file_index_max: usize,
    pub file_index_depth: usize,
    pub include_hidden_files: bool,
    /// Extra folders scanned for portable apps, AppImages and executables.
    pub app_dirs: Vec<String>,
    /// External terminal program for `>` commands. Empty means auto-detect.
    pub terminal: String,
    /// Shell used for `>` commands and shell aliases. Empty uses $SHELL or the platform fallback.
    pub shell: String,
    pub clipboard_enabled: bool,
    pub clipboard_limit: usize,
    pub clipboard_retention_days: u32,
    pub snippets: Vec<Snippet>,
    pub max_results: usize,
    pub usage_ranking: bool,
    /// Disable the system input method while typing in the launcher search box.
    /// Pinyin matching still finds Chinese apps/files without an IME.
    pub disable_search_ime: bool,
    pub hide_on_blur: bool,
    /// Hide the window from the taskbar when idle, leaving only the tray icon.
    pub hide_to_tray: bool,
    pub clipboard_keyword: String,
    pub clipboard_aliases: Vec<String>,
    pub snippet_keyword: String,
    pub aliases: Vec<Alias>,
    pub favorites: Vec<Favorite>,
    pub auto_paste: bool,
    /// Logical center of the main launcher window; `None` centers on the
    /// current monitor. Kept independent from the settings window position.
    #[serde(default)]
    pub launcher_center: Option<[f32; 2]>,
    /// Logical center of the settings window; independently positionable and
    /// centered by default.
    #[serde(default)]
    pub settings_center: Option<[f32; 2]>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey(),
            dark_mode: true,
            language: "en".into(),
            accent: "amber".into(),
            opacity: 0.97,
            web_searches: Vec::new(),
            file_index_enabled: true,
            file_roots: Vec::new(),
            file_index_max: 120_000,
            file_index_depth: 8,
            include_hidden_files: false,
            app_dirs: Vec::new(),
            terminal: String::new(),
            shell: String::new(),
            clipboard_enabled: false,
            clipboard_limit: 200,
            clipboard_retention_days: 7,
            snippets: Vec::new(),
            max_results: 60,
            usage_ranking: true,
            disable_search_ime: false,
            hide_on_blur: false,
            hide_to_tray: true,
            clipboard_keyword: DEFAULT_CLIPBOARD_KEYWORD.into(),
            clipboard_aliases: default_clipboard_aliases(),
            snippet_keyword: "snip".into(),
            aliases: default_aliases(),
            favorites: Vec::new(),
            auto_paste: false,
            launcher_center: None,
            settings_center: None,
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
        let mut seen_app_dirs = std::collections::HashSet::new();
        self.app_dirs.retain_mut(|dir| {
            let trimmed = dir.trim();
            if trimmed.is_empty()
                || trimmed.chars().any(char::is_control)
                || !seen_app_dirs.insert(trimmed.to_string())
            {
                return false;
            }
            *dir = trimmed.to_string();
            true
        });
        self.app_dirs.truncate(100);
        self.terminal = self.terminal.trim().to_string();
        if self.terminal.chars().any(char::is_control) || self.terminal.chars().count() > 1024 {
            self.terminal.clear();
        }
        self.shell = self.shell.trim().to_string();
        if self.shell.chars().any(char::is_control) || self.shell.chars().count() > 1024 {
            self.shell.clear();
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = default_hotkey();
        }
        for center in [&mut self.launcher_center, &mut self.settings_center] {
            if let Some(point) = center {
                if !point[0].is_finite() || !point[1].is_finite() {
                    *center = None;
                }
            }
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
        // Older configs stored Google/DuckDuckGo/etc. as built-in web searches.
        // Convert them to normal aliases so there is one URL/keyword mechanism.
        let legacy_web_searches = std::mem::take(&mut self.web_searches);
        for search in legacy_web_searches {
            let keyword = search.keyword.trim().to_lowercase();
            let name = search.name.trim().to_string();
            let url = search.url.trim().to_string();
            if !search.enabled || keyword.is_empty() || name.is_empty() || url.is_empty() {
                continue;
            }
            if self
                .aliases
                .iter()
                .any(|alias| alias.keyword.eq_ignore_ascii_case(&keyword))
            {
                continue;
            }
            self.aliases.push(Alias {
                name,
                keyword,
                action: ShortcutAction::Url { url },
            });
        }
        // Aliases need a keyword, a display name and a usable target; keep the
        // first entry for each keyword (case-insensitive).
        let mut seen_alias_keywords = std::collections::HashSet::new();
        self.aliases.retain_mut(|alias| {
            alias.name = alias.name.trim().to_string();
            alias.keyword = alias.keyword.trim().to_string();
            if alias.name.is_empty()
                || alias.keyword.is_empty()
                || alias.action.is_blank()
                || !seen_alias_keywords.insert(alias.keyword.to_lowercase())
            {
                return false;
            }
            alias.keyword = alias.keyword.to_lowercase();
            true
        });
        self.aliases.truncate(500);
        let mut seen_favorites = std::collections::HashSet::new();
        self.favorites.retain_mut(|favorite| {
            favorite.id = favorite.id.trim().to_string();
            favorite.title = favorite.title.trim().to_string();
            favorite.subtitle = favorite.subtitle.trim().to_string();
            if favorite.title.is_empty() || favorite.action.is_blank() {
                return false;
            }
            if favorite.id.is_empty() {
                favorite.id = format!("favorite:{}", favorite.title.to_lowercase());
            }
            seen_favorites.insert(favorite.id.clone())
        });
        self.favorites.truncate(500);
        self.language = crate::i18n::Language::from_config(&self.language)
            .code()
            .to_string();
        let known_accent = ["amber", "teal", "blue", "rose", "violet", "lime"];
        if !known_accent.contains(&self.accent.as_str()) {
            self.accent = "amber".into();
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let config = Config::default();
        assert!(config.aliases.iter().any(|alias| alias.keyword == "g"));
        assert!(config.aliases.iter().any(|alias| alias.keyword == "ds"));
        assert!(config.web_searches.is_empty());
        assert!(
            !config.clipboard_enabled,
            "clipboard history must be opt-in"
        );
        assert!(!config.disable_search_ime);
        assert!((0.6..=1.0).contains(&config.opacity));
        if cfg!(target_os = "macos") {
            assert_eq!(config.hotkey, "Option+Space");
        } else {
            assert_eq!(config.hotkey, "Alt+Space");
        }
    }

    #[test]
    fn legacy_web_searches_migrate_to_aliases() {
        let mut config: Config = serde_json::from_str(
            r#"{"web_searches":[{"keyword":"g","name":"Google","url":"https://www.google.com/search?q={query}"}]}"#,
        )
        .unwrap();
        config.sanitize();
        let google = config
            .aliases
            .iter()
            .find(|alias| alias.keyword == "g")
            .expect("legacy web search should become an alias");
        assert_eq!(google.name, "Google");
        assert!(matches!(
            &google.action,
            ShortcutAction::Url { url } if url.contains("{query}")
        ));
        assert!(config.web_searches.is_empty());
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
    fn sanitize_cleans_app_dirs_and_terminal() {
        let mut config = Config {
            app_dirs: vec![
                "  ~/Apps  ".into(),
                "".into(),
                "~/Apps".into(),
                "bad\nline".into(),
            ],
            terminal: "  kitty\n".into(),
            shell: "  /bin/zsh ".into(),
            ..Default::default()
        };
        config.sanitize();
        assert_eq!(config.app_dirs, vec!["~/Apps".to_string()]);
        assert_eq!(config.terminal, "kitty");
        assert_eq!(config.shell, "/bin/zsh");

        let mut config = Config {
            terminal: "kit\nty".into(),
            shell: "zsh\n--login".into(),
            ..Default::default()
        };
        config.sanitize();
        assert!(config.terminal.is_empty());
        assert!(config.shell.is_empty());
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
    fn sanitize_dedupes_aliases_and_favorites() {
        let mut config = Config {
            aliases: vec![
                Alias {
                    name: " Docs ".into(),
                    keyword: " DOC ".into(),
                    action: ShortcutAction::Url {
                        url: "https://example.com".into(),
                    },
                },
                Alias {
                    name: "Duplicate".into(),
                    keyword: "doc".into(),
                    action: ShortcutAction::Copy { text: "x".into() },
                },
                Alias {
                    name: "Empty".into(),
                    keyword: "e".into(),
                    action: ShortcutAction::Path { path: "   ".into() },
                },
            ],
            favorites: vec![
                Favorite {
                    id: "app:foo".into(),
                    title: "Foo".into(),
                    subtitle: String::new(),
                    action: ShortcutAction::App { name: "Foo".into() },
                },
                Favorite {
                    id: "app:foo".into(),
                    title: "Foo again".into(),
                    subtitle: String::new(),
                    action: ShortcutAction::App { name: "Foo".into() },
                },
            ],
            ..Default::default()
        };
        config.sanitize();
        assert_eq!(config.aliases.len(), 1);
        assert_eq!(config.aliases[0].name, "Docs");
        assert_eq!(config.aliases[0].keyword, "doc");
        assert_eq!(config.favorites.len(), 1);
        assert_eq!(config.favorites[0].title, "Foo");
    }

    #[test]
    fn shortcut_action_serialization_is_tagged() {
        let config = Config {
            aliases: vec![Alias {
                name: "Example".into(),
                keyword: "ex".into(),
                action: ShortcutAction::Path {
                    path: "~/docs".into(),
                },
            }],
            favorites: vec![Favorite {
                id: "f1".into(),
                title: "Example".into(),
                subtitle: "Sub".into(),
                action: ShortcutAction::Extension {
                    extension_id: "ai.ds".into(),
                    command_id: "open".into(),
                    args: String::new(),
                    keyword: "ds".into(),
                },
            }],
            ..Default::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""type":"path""#));
        assert!(json.contains(r#""type":"extension""#));
        let decoded: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.aliases, config.aliases);
        assert_eq!(decoded.favorites, config.favorites);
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
