use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn default_schema() -> u32 {
    1
}

fn default_input() -> InputMode {
    InputMode::Argv
}

fn default_argument() -> ArgumentMode {
    ArgumentMode::Optional
}

fn default_timeout() -> u64 {
    5_000
}

fn default_name() -> String {
    "Workflow".to_string()
}

fn default_with_space() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    /// Append the input as one command-line argument.
    Argv,
    /// Replace `{query}` / `{arg}` placeholders in command arguments.
    Placeholder,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArgumentMode {
    Required,
    Optional,
    #[serde(rename = "none")]
    NoArgument,
}

/// A command to execute: either an explicit program and argument list, or a
/// compact argv array. No shell is involved unless the workflow chooses one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandSpec {
    Program {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Argv(Vec<String>),
}

impl CommandSpec {
    pub fn program_and_args(&self) -> (String, Vec<String>) {
        match self {
            CommandSpec::Program { program, args, .. } => (program.clone(), args.clone()),
            CommandSpec::Argv(argv) => {
                let mut iterator = argv.iter().cloned();
                let program = iterator.next().unwrap_or_default();
                (program, iterator.collect())
            }
        }
    }

    pub fn cwd(&self) -> Option<&str> {
        match self {
            CommandSpec::Program { cwd, .. } => cwd.as_deref(),
            CommandSpec::Argv(_) => None,
        }
    }

    pub fn env(&self) -> &BTreeMap<String, String> {
        static EMPTY: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
        match self {
            CommandSpec::Program { env, .. } => env,
            CommandSpec::Argv(_) => EMPTY.get_or_init(BTreeMap::new),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            CommandSpec::Program { program, .. } => program.trim().is_empty(),
            CommandSpec::Argv(argv) => argv.first().is_none_or(|program| program.trim().is_empty()),
        }
    }

    /// A shell command as a program spec. The caller supplies the shell and its
    /// flag arguments (for example `["sh", "-c", script]`).
    pub fn from_argv(argv: Vec<String>) -> Self {
        CommandSpec::Argv(argv)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptFilter {
    pub command: CommandSpec,
    #[serde(default = "default_input")]
    pub input: InputMode,
    /// Shell escaping bitmask applied to `{query}` in Placeholder mode.
    /// 1 spaces, 2 backquotes, 4 double quotes, 8 brackets, 16 semicolons,
    /// 32 dollars, 64 backslashes. Imported Alfred workflows use the same bits.
    #[serde(default)]
    pub escaping: u8,
    #[serde(default = "default_argument")]
    pub argument: ArgumentMode,
    /// When true, the script runs once and Kestrel fuzzy-filters its output as
    /// the user keeps typing (like Alfred's "Alfred filters results").
    #[serde(default)]
    pub filter_results: bool,
    #[serde(default)]
    pub queue_delay_ms: u64,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default)]
    pub placeholder_title: Option<String>,
    #[serde(default)]
    pub placeholder_subtitle: Option<String>,
    #[serde(default)]
    pub environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunScript {
    pub command: CommandSpec,
    #[serde(default = "default_input")]
    pub input: InputMode,
    /// See `ScriptFilter::escaping`.
    #[serde(default)]
    pub escaping: u8,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenUrl {
    pub url: String,
    /// Percent-encode substituted values. Leave false for templates that pass a
    /// complete URL through unchanged.
    #[serde(default)]
    pub encode: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CopyText {
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notify {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenPath {
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Object {
    ScriptFilter(ScriptFilter),
    RunScript(RunScript),
    OpenUrl(OpenUrl),
    Copy(CopyText),
    Notify(Notify),
    OpenPath(OpenPath),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Trigger {
    pub keyword: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    /// Object executed when the trigger fires.
    pub target: String,
    #[serde(default = "default_with_space")]
    pub with_space: bool,
}

fn default_schema_field() -> u32 {
    default_schema()
}

/// A workflow is a declarative JSON document (`workflow.json`) plus optional
/// helper files (scripts, icons) in its own directory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workflow {
    #[serde(default = "default_schema_field")]
    pub schema: u32,
    #[serde(default)]
    pub id: String,
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub bundle_id: Option<String>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
    #[serde(default)]
    pub objects: BTreeMap<String, Object>,
    #[serde(default)]
    pub connections: BTreeMap<String, Vec<String>>,
    /// Human-readable provenance such as `alfredworkflow:sample.alfredworkflow`.
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Filesystem location of the workflow directory. Filled in by the manager.
    #[serde(skip)]
    pub dir: PathBuf,
}

impl Workflow {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            schema: 1,
            id: id.into(),
            name: name.into(),
            version: "1.0.0".into(),
            description: String::new(),
            author: String::new(),
            bundle_id: None,
            variables: BTreeMap::new(),
            triggers: Vec::new(),
            objects: BTreeMap::new(),
            connections: BTreeMap::new(),
            source: None,
            warnings: Vec::new(),
            dir: PathBuf::new(),
        }
    }

    pub fn object(&self, id: &str) -> Option<&Object> {
        self.objects.get(id)
    }

    pub fn next_objects(&self, id: &str) -> &[String] {
        self.connections.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Normalise IDs, drop broken references and describe the changes.
    pub fn validate(&mut self) -> Vec<String> {
        let mut messages = Vec::new();
        if self.schema > 1 {
            messages.push(format!(
                "Workflow schema {} is newer than supported schema 1",
                self.schema
            ));
        }
        if self.id.trim().is_empty() {
            self.id = crate::util::slugify(&self.name);
            messages.push(format!("Missing workflow id; using `{}`", self.id));
        }
        if self.name.trim().is_empty() {
            self.name = self.id.clone();
        }
        self.triggers
            .retain(|trigger| !trigger.keyword.trim().is_empty());
        self.triggers.retain(|trigger| {
            if self.objects.contains_key(&trigger.target) {
                true
            } else {
                messages.push(format!(
                    "Trigger `{}` points to missing object `{}`",
                    trigger.keyword, trigger.target
                ));
                false
            }
        });
        for (id, object) in &self.objects {
            match object {
                Object::ScriptFilter(filter) if filter.command.is_empty() => {
                    messages.push(format!("Script filter `{id}` has an empty command"));
                }
                Object::RunScript(script) if script.command.is_empty() => {
                    messages.push(format!("Run script `{id}` has an empty command"));
                }
                _ => {}
            }
        }
        let object_ids: Vec<String> = self.objects.keys().cloned().collect();
        for id in &object_ids {
            if let Some(next) = self.connections.get(id) {
                for target in next {
                    if !self.objects.contains_key(target) {
                        messages.push(format!(
                            "Connection `{id}` → `{target}` points to a missing object"
                        ));
                    }
                }
            }
        }
        for (id, next) in &mut self.connections {
            next.retain(|target| self.objects.contains_key(target));
            if next.is_empty() {
                // leave the empty vector; it is harmless and keeps JSON shape stable
            }
            let _ = id;
        }
        if self.version.trim().is_empty() {
            self.version = "1.0.0".into();
        }
        messages
    }

    /// Find the longest matching trigger for a query.
    pub fn match_trigger(&self, query: &str) -> Option<(Trigger, String)> {
        let mut candidates: Vec<(&Trigger, String)> = Vec::new();
        for trigger in &self.triggers {
            if let Some(rest) = match_keyword(query, &trigger.keyword, trigger.with_space) {
                candidates.push((trigger, rest));
            }
        }
        candidates.sort_by(|(trigger_a, _), (trigger_b, _)| {
            trigger_b
                .keyword
                .chars()
                .count()
                .cmp(&trigger_a.keyword.chars().count())
                .then_with(|| trigger_a.keyword.cmp(&trigger_b.keyword))
        });
        candidates
            .into_iter()
            .next()
            .map(|(trigger, rest)| (trigger.clone(), rest))
    }

    /// Substitute `{query}`, `{arg}`, `{var:name}` and `{const:name}` in text.
    pub fn substitute(
        template: &str,
        query: &str,
        variables: &BTreeMap<String, String>,
        url_encode: bool,
    ) -> String {
        let encoded = if url_encode {
            percent_encode(query)
        } else {
            query.to_string()
        };
        let mut out = template.to_string();
        out = out.replace("{query}", &encoded);
        out = out.replace("{arg}", &encoded);
        for (name, value) in variables {
            let value = if url_encode {
                percent_encode(value)
            } else {
                value.clone()
            };
            out = out.replace(&format!("{{var:{name}}}"), &value);
            out = out.replace(&format!("{{const:{name}}}"), &value);
        }
        out
    }
}

/// Case-insensitive keyword matching with optional argument separation.
pub fn match_keyword(query: &str, keyword: &str, with_space: bool) -> Option<String> {
    if keyword.trim().is_empty() {
        return None;
    }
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
    if !with_space {
        return None;
    }
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim_start().to_string())
    } else {
        None
    }
}

/// Minimal RFC 3986 percent-encoding for query values.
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

/// Apply Alfred's shell escaping bitmask to a query before inserting it into a
/// script argument in Placeholder mode.
pub fn escape_query(input: &str, mask: u8) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let escape = match ch {
            ' ' => mask & 1 != 0,
            '`' => mask & 2 != 0,
            '"' => mask & 4 != 0,
            '[' | ']' | '(' | ')' | '{' | '}' => mask & 8 != 0,
            ';' => mask & 16 != 0,
            '$' => mask & 32 != 0,
            '\\' => mask & 64 != 0,
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Workflow {
        let mut workflow = Workflow::new("demo", "Demo");
        workflow.objects.insert(
            "filter".into(),
            Object::ScriptFilter(ScriptFilter {
                command: CommandSpec::Argv(vec!["sh".into(), "-c".into(), "echo hi".into()]),
                input: InputMode::Argv,
                escaping: 0,
                argument: ArgumentMode::Optional,
                filter_results: false,
                queue_delay_ms: 0,
                timeout_ms: 5_000,
                placeholder_title: None,
                placeholder_subtitle: None,
                environment: BTreeMap::new(),
            }),
        );
        workflow.objects.insert(
            "copy".into(),
            Object::Copy(CopyText {
                text: "{query}".into(),
            }),
        );
        workflow
            .connections
            .insert("filter".into(), vec!["copy".into()]);
        workflow.triggers.push(Trigger {
            keyword: "hi".into(),
            title: "Say hi".into(),
            subtitle: "Demo".into(),
            target: "filter".into(),
            with_space: true,
        });
        workflow
    }

    #[test]
    fn keyword_matching_rules() {
        assert_eq!(match_keyword("hi", "hi", true).as_deref(), Some(""));
        assert_eq!(
            match_keyword("hi there", "hi", true).as_deref(),
            Some("there")
        );
        assert_eq!(match_keyword("hi there", "hi", false), None);
        assert_eq!(match_keyword("history", "hi", true), None);
        assert_eq!(match_keyword("HI  Bob", "hi", true).as_deref(), Some("Bob"));
    }

    #[test]
    fn validation_drops_missing_targets() {
        let mut workflow = sample();
        workflow
            .connections
            .get_mut("filter")
            .unwrap()
            .push("missing".into());
        workflow.triggers.push(Trigger {
            keyword: "broken".into(),
            title: String::new(),
            subtitle: String::new(),
            target: "nope".into(),
            with_space: true,
        });
        let messages = workflow.validate();
        assert!(messages
            .iter()
            .any(|message| message.contains("missing object")));
        assert_eq!(workflow.connections["filter"].len(), 1);
        assert_eq!(workflow.triggers.len(), 1);
    }

    #[test]
    fn substitution_and_encoding() {
        let mut vars = BTreeMap::new();
        vars.insert("name".into(), "world".into());
        assert_eq!(
            Workflow::substitute("{query} {var:name}", "a b", &vars, false),
            "a b world"
        );
        assert_eq!(
            Workflow::substitute("https://example.com/?q={query}", "a b&c", &vars, true),
            "https://example.com/?q=a%20b%26c"
        );
    }

    #[test]
    fn serde_round_trip() {
        let workflow = sample();
        let json = serde_json::to_string(&workflow).unwrap();
        let decoded: Workflow = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.id, "demo");
        assert!(decoded.objects.contains_key("filter"));
        let trigger_json = r#"{"keyword":"x","target":"filter"}"#;
        let trigger: Trigger = serde_json::from_str(trigger_json).unwrap();
        assert!(trigger.with_space);
        assert_eq!(trigger.target, "filter");
    }

    #[test]
    fn alfred_escaping_bits() {
        assert_eq!(
            escape_query("a b\"c$d\\e;f", 1 | 4 | 32 | 64),
            "a\\ b\\\"c\\$d\\\\e;f"
        );
        assert_eq!(escape_query("a b", 0), "a b");
    }
}
