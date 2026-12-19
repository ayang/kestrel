use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

fn default_schema() -> u32 {
    1
}

fn default_version() -> String {
    "1.0.0".to_string()
}

fn default_input() -> InputMode {
    InputMode::Optional
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    Required,
    Optional,
    #[serde(rename = "none")]
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ActionSpec {
    Copy {
        #[serde(default)]
        text: String,
    },
    OpenUrl {
        url: String,
        #[serde(default = "default_true")]
        encode: bool,
    },
    OpenPath {
        #[serde(default)]
        path: String,
    },
    LaunchApp {
        #[serde(default)]
        app: Option<String>,
        #[serde(default)]
        program: Option<String>,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
    },
    Notify {
        #[serde(default)]
        title: String,
        #[serde(default)]
        text: String,
    },
}

impl ActionSpec {
    pub fn permission(&self) -> &'static str {
        match self {
            ActionSpec::Copy { .. } => "clipboard.write",
            ActionSpec::OpenUrl { .. } => "open_url",
            ActionSpec::OpenPath { .. } => "open_path",
            ActionSpec::LaunchApp { .. } => "launch_app",
            ActionSpec::Notify { .. } => "notify",
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            ActionSpec::Copy { .. } => "copy",
            ActionSpec::OpenUrl { .. } => "open_url",
            ActionSpec::OpenPath { .. } => "open_path",
            ActionSpec::LaunchApp { .. } => "launch_app",
            ActionSpec::Notify { .. } => "notify",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default = "default_input")]
    pub input: InputMode,
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
    #[serde(default)]
    pub handler: Option<String>,
    /// Optional suggested arguments surfaced after the keyword and completed
    /// with Tab.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub completions: Vec<String>,
}

impl Default for Command {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            keywords: Vec::new(),
            input: default_input(),
            actions: Vec::new(),
            handler: None,
            completions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Extension {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Extension-level keywords open a command menu (or act as the single
    /// command's keywords when the extension has exactly one command).
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Optional JavaScript entry file relative to the extension directory.
    #[serde(default)]
    pub main: Option<String>,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(skip)]
    pub dir: PathBuf,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

impl Default for Extension {
    fn default() -> Self {
        Self {
            schema: default_schema(),
            id: String::new(),
            name: String::new(),
            version: default_version(),
            description: String::new(),
            author: String::new(),
            keywords: Vec::new(),
            permissions: Vec::new(),
            main: None,
            commands: Vec::new(),
            dir: PathBuf::new(),
            warnings: Vec::new(),
        }
    }
}

impl Extension {
    pub fn validate(&mut self) -> Vec<String> {
        let mut messages = Vec::new();
        if self.schema > 1 {
            messages.push(format!(
                "Extension schema {} is newer than supported schema 1",
                self.schema
            ));
        }
        self.id = self.id.trim().to_string();
        if self.id.is_empty() {
            self.id = crate::util::slugify(&self.name);
            messages.push(format!("Missing extension id; using `{}`", self.id));
        } else if !self
            .id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
            || self.id.starts_with('.')
            || self.id.contains("..")
        {
            let safe = crate::util::slugify(&self.id);
            messages.push(format!(
                "Invalid extension id `{}`; using `{safe}`",
                self.id
            ));
            self.id = safe;
        }
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            self.name = self.id.clone();
        }
        if self.version.trim().is_empty() {
            self.version = "1.0.0".to_string();
        }
        self.keywords = clean_keywords(&self.keywords);
        self.permissions = clean_keywords(&self.permissions);
        self.main = self
            .main
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);

        if self.commands.is_empty() {
            messages.push("Extension has no commands".to_string());
        }

        let mut command_ids = HashSet::new();
        for (index, command) in self.commands.iter_mut().enumerate() {
            command.id = command.id.trim().to_string();
            if command.id.is_empty() {
                command.id = format!("command-{}", index + 1);
                messages.push(format!(
                    "Command {} is missing an id; using `{}`",
                    index + 1,
                    command.id
                ));
            }
            command.name = command.name.trim().to_string();
            if command.name.is_empty() {
                command.name = command.id.clone();
            }
            command.keywords = clean_keywords(&command.keywords);
            command.completions = clean_keywords(&command.completions);
            command.completions.truncate(100);
            command.handler = command
                .handler
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);

            if !command_ids.insert(command.id.to_lowercase()) {
                messages.push(format!("Duplicate command id `{}`", command.id));
            }
            if command.handler.is_some() && self.main.is_none() {
                messages.push(format!(
                    "Command `{}` uses a handler but the extension has no `main` script",
                    command.id
                ));
            }
            if command.handler.is_none() && command.actions.is_empty() {
                messages.push(format!(
                    "Command `{}` has neither actions nor a handler",
                    command.id
                ));
            }
            for action in &command.actions {
                match action {
                    ActionSpec::OpenUrl { url, .. } if url.trim().is_empty() => {
                        messages.push(format!("Command `{}` has an empty open_url", command.id))
                    }
                    ActionSpec::LaunchApp { app, program, .. }
                        if app.as_deref().is_none_or(|value| value.trim().is_empty())
                            && program
                                .as_deref()
                                .is_none_or(|value| value.trim().is_empty()) =>
                    {
                        messages.push(format!(
                            "Command `{}` has launch_app without app or program",
                            command.id
                        ))
                    }
                    _ => {}
                }
            }
        }
        messages
    }

    pub fn is_usable(&self) -> bool {
        self.schema <= 1 && !self.id.trim().is_empty() && !self.commands.is_empty()
    }

    pub fn command(&self, id: &str) -> Option<&Command> {
        self.commands
            .iter()
            .find(|command| command.id.eq_ignore_ascii_case(id))
    }

    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions
            .iter()
            .any(|declared| declared.eq_ignore_ascii_case(permission))
    }

    pub fn command_keywords(&self, command: &Command) -> Vec<String> {
        if !command.keywords.is_empty() {
            command.keywords.clone()
        } else if self.commands.len() == 1 {
            self.keywords.clone()
        } else {
            Vec::new()
        }
    }

    pub fn command_primary_keyword(&self, command: &Command) -> Option<String> {
        self.command_keywords(command).into_iter().next()
    }

    /// Completions for the current argument prefix, preferring prefix matches
    /// and then fuzzy matches, up to `limit`.
    pub fn completions_for(&self, command: &Command, args: &str, limit: usize) -> Vec<String> {
        let prefix = args.trim().to_lowercase();
        let mut prefix_hits = Vec::new();
        let mut fuzzy_hits = Vec::new();
        for completion in &command.completions {
            let lower = completion.to_lowercase();
            if prefix.is_empty() || lower.starts_with(&prefix) {
                prefix_hits.push(completion.clone());
            } else if crate::fuzzy::score_terms(&prefix, &lower).is_some() {
                fuzzy_hits.push(completion.clone());
            }
        }
        prefix_hits.extend(fuzzy_hits);
        prefix_hits.truncate(limit);
        prefix_hits
    }

    pub fn first_completion(&self, command: &Command, args: &str) -> Option<String> {
        let prefix = args.trim().to_lowercase();
        command
            .completions
            .iter()
            .find(|completion| completion.to_lowercase().starts_with(&prefix))
            .cloned()
    }

    pub fn substitute(&self, template: &str, query: &str, keyword: &str, encode: bool) -> String {
        let query = if encode {
            percent_encode(query)
        } else {
            query.to_string()
        };
        let keyword = if encode {
            percent_encode(keyword)
        } else {
            keyword.to_string()
        };
        let mut out = template.to_string();
        out = out.replace("{query}", &query);
        out = out.replace("{arg}", &query);
        out = out.replace("{keyword}", &keyword);
        out
    }
}

fn clean_keywords(values: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for value in values {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if seen.insert(value.to_lowercase()) {
            out.push(value.to_string());
        }
    }
    out
}

/// Case-insensitive keyword matching. A keyword matches when it is the whole
/// query or is followed by whitespace.
pub fn match_keyword(query: &str, keyword: &str) -> Option<String> {
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return None;
    }
    let query = query.trim_start();
    let query_lower = query.to_lowercase();
    let keyword_lower = keyword.to_lowercase();
    if !query_lower.starts_with(&keyword_lower) {
        return None;
    }
    let keyword_chars = keyword.chars().count();
    let byte_index = query
        .char_indices()
        .nth(keyword_chars)
        .map(|(index, _)| index)
        .unwrap_or(query.len());
    let rest = &query[byte_index..];
    if rest.is_empty() {
        return Some(String::new());
    }
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim_start().to_string())
    } else {
        None
    }
}

pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_validates_and_matches_keywords() {
        let mut extension = Extension {
            id: "tools.pdf".into(),
            name: "PDF Tools".into(),
            keywords: vec!["pdf".into()],
            main: Some("main.js".into()),
            permissions: vec!["notify".into(), "notify".into()],
            commands: vec![
                Command {
                    id: "read".into(),
                    name: "Read PDF".into(),
                    description: "Extract text".into(),
                    keywords: vec!["pdf read".into()],
                    input: InputMode::Required,
                    actions: vec![],
                    handler: Some("read".into()),
                    ..Default::default()
                },
                Command {
                    id: "write".into(),
                    name: "Write PDF".into(),
                    description: String::new(),
                    keywords: vec!["pdf write".into()],
                    input: InputMode::Required,
                    actions: vec![],
                    handler: Some("write".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let messages = extension.validate();
        assert!(messages.is_empty(), "{messages:?}");
        assert_eq!(extension.permissions, vec!["notify"]);
        assert_eq!(
            match_keyword("pdf read file.pdf", "pdf read"),
            Some("file.pdf".into())
        );
        assert_eq!(match_keyword("pdfreader", "pdf read"), None);
        assert_eq!(
            extension.substitute(
                "https://example.com/?q={query}&k={keyword}",
                "a b",
                "pdf read",
                true
            ),
            "https://example.com/?q=a%20b&k=pdf%20read"
        );
    }
}
