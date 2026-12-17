use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Application,
    File,
    Folder,
    Calculation,
    WebSearch,
    Clipboard,
    Snippet,
    Workflow,
    Command,
    Setting,
    History,
    Info,
    Error,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Application => "Application",
            ItemKind::File => "File",
            ItemKind::Folder => "Folder",
            ItemKind::Calculation => "Calculator",
            ItemKind::WebSearch => "Web Search",
            ItemKind::Clipboard => "Clipboard",
            ItemKind::Snippet => "Snippet",
            ItemKind::Workflow => "Workflow",
            ItemKind::Command => "Command",
            ItemKind::Setting => "Settings",
            ItemKind::History => "History",
            ItemKind::Info => "Info",
            ItemKind::Error => "Error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Appearance,
    Files,
    Clipboard,
    Workflows,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [
        SettingsTab::General,
        SettingsTab::Appearance,
        SettingsTab::Files,
        SettingsTab::Clipboard,
        SettingsTab::Workflows,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Files => "Files",
            SettingsTab::Clipboard => "Clipboard",
            SettingsTab::Workflows => "Workflows",
            SettingsTab::About => "About",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            SettingsTab::General => "G",
            SettingsTab::Appearance => "A",
            SettingsTab::Files => "F",
            SettingsTab::Clipboard => "C",
            SettingsTab::Workflows => "W",
            SettingsTab::About => "i",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemCommand {
    LockScreen,
    Sleep,
    EmptyTrash,
}

impl SystemCommand {
    pub fn title(self) -> &'static str {
        match self {
            SystemCommand::LockScreen => "Lock Screen",
            SystemCommand::Sleep => "Sleep",
            SystemCommand::EmptyTrash => "Empty Trash",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            SystemCommand::LockScreen => "Lock this session",
            SystemCommand::Sleep => "Put the computer to sleep",
            SystemCommand::EmptyTrash => "Permanently delete items in the trash",
        }
    }
}

/// State passed to the workflow engine when a script-filter result is actioned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowSelection {
    pub workflow_id: String,
    /// The script-filter/object that produced the item.
    pub node_id: String,
    /// First connected object to execute, if any.
    pub next: Option<String>,
    pub args: Vec<String>,
    pub variables: BTreeMap<String, String>,
    pub valid: bool,
    pub autocomplete: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Spawn a local program (desktop applications on Linux).
    Launch(LaunchSpec),
    /// Open a file, folder, application bundle or URL with the OS handler.
    OpenPath(PathBuf),
    /// Show a file in the system file manager.
    Reveal(PathBuf),
    OpenUrl(String),
    /// Copy text (or an item) to the clipboard.
    CopyText(String),
    /// A result produced by a workflow script filter.
    WorkflowResult(WorkflowSelection),
    /// A keyword trigger connected directly to a workflow action.
    WorkflowTrigger {
        workflow_id: String,
        target: String,
        args: Vec<String>,
    },
    /// Replace the search text (workflow autocomplete / placeholder).
    Autocomplete(String),
    Settings(Option<SettingsTab>),
    System(SystemCommand),
    /// Run a command through the platform shell after an explicit `>` prefix.
    RunShell(String),
    ClearClipboard,
    ReindexFiles,
    ReloadWorkflows,
    Hide,
    Quit,
    None,
}

#[derive(Clone, Debug)]
pub struct LauncherItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: ItemKind,
    pub action: Action,
    pub score: f32,
    pub badge: Option<String>,
    pub path: Option<PathBuf>,
    pub copy_text: Option<String>,
    /// Optional icon file for workflow-provided icons (PNG/JPEG).
    pub icon_path: Option<PathBuf>,
    pub valid: bool,
}

impl LauncherItem {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        kind: ItemKind,
        action: Action,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            kind,
            action,
            score: 0.0,
            badge: None,
            path: None,
            copy_text: None,
            icon_path: None,
            valid: true,
        }
    }

    pub fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn with_path(mut self, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        self.subtitle = if self.subtitle.is_empty() {
            path.display().to_string()
        } else {
            self.subtitle.clone()
        };
        self.path = Some(path);
        self
    }

    pub fn with_copy_text(mut self, text: impl Into<String>) -> Self {
        self.copy_text = Some(text.into());
        self
    }

    pub fn with_icon(mut self, path: impl Into<PathBuf>) -> Self {
        self.icon_path = Some(path.into());
        self
    }

    /// The best text to place on the clipboard for Cmd/Ctrl+C.
    pub fn copy_payload(&self) -> Option<String> {
        if let Some(text) = &self.copy_text {
            return Some(text.clone());
        }
        match &self.action {
            Action::OpenPath(path) | Action::Reveal(path) => Some(path.display().to_string()),
            Action::OpenUrl(url) => Some(url.clone()),
            Action::CopyText(text) => Some(text.clone()),
            Action::WorkflowResult(selection) => {
                if selection.args.is_empty() {
                    None
                } else {
                    Some(selection.args.join("\n"))
                }
            }
            _ => self.path.as_ref().map(|path| path.display().to_string()),
        }
    }

    pub fn reveal_target(&self) -> Option<PathBuf> {
        self.path.clone().or_else(|| match &self.action {
            Action::OpenPath(path) | Action::Reveal(path) => Some(path.clone()),
            _ => None,
        })
    }
}

/// A result returned by a workflow script filter. Mirrors the Alfred JSON format.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct WorkflowResultItem {
    #[serde(default)]
    pub uid: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub arg: Option<serde_json::Value>,
    #[serde(default)]
    pub autocomplete: Option<String>,
    #[serde(default = "default_valid")]
    pub valid: bool,
    #[serde(default)]
    pub r#match: Option<String>,
    #[serde(default)]
    pub icon: Option<WorkflowIcon>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default, rename = "type")]
    pub result_type: Option<String>,
    #[serde(default)]
    pub quicklookurl: Option<String>,
}

fn default_valid() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct WorkflowIcon {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, rename = "type")]
    pub icon_type: Option<String>,
    #[serde(default)]
    pub resize: Option<String>,
}

impl WorkflowResultItem {
    pub fn title_text(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| "Untitled result".to_string())
    }

    /// Flatten Alfred's `arg` (string, number, bool or array) into argv entries.
    pub fn args(&self) -> Vec<String> {
        match &self.arg {
            Some(serde_json::Value::Array(values)) => values
                .iter()
                .map(|value| match value {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                })
                .collect(),
            Some(serde_json::Value::String(text)) => vec![text.clone()],
            Some(serde_json::Value::Null) | None => Vec::new(),
            Some(other) => vec![other.to_string()],
        }
    }
}

/// Parse the top-level JSON emitted by a Script Filter.
#[derive(Clone, Debug, Deserialize, Default)]
pub struct WorkflowScriptOutput {
    #[serde(default)]
    pub items: Vec<WorkflowResultItem>,
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub skipknowledge: bool,
    #[serde(default)]
    pub rerun: Option<f64>,
    #[serde(default)]
    pub cache: Option<WorkflowCacheHint>,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct WorkflowCacheHint {
    #[serde(default)]
    pub seconds: u64,
    #[serde(default)]
    pub loosereload: bool,
}
