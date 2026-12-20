use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Application,
    File,
    Folder,
    Calculation,
    WebSearch,
    Clipboard,
    Snippet,
    Extension,
    Command,
    Setting,
    History,
    Info,
    Error,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        let label = match self {
            ItemKind::Application => "Application",
            ItemKind::File => "File",
            ItemKind::Folder => "Folder",
            ItemKind::Calculation => "Calculator",
            ItemKind::WebSearch => "Web Search",
            ItemKind::Clipboard => "Clipboard",
            ItemKind::Snippet => "Snippet",
            ItemKind::Extension => "Extension",
            ItemKind::Command => "Command",
            ItemKind::Setting => "Settings",
            ItemKind::History => "History",
            ItemKind::Info => "Info",
            ItemKind::Error => "Error",
        };
        crate::i18n::tr(label)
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
    Aliases,
    Appearance,
    Files,
    Clipboard,
    Extensions,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 7] = [
        SettingsTab::General,
        SettingsTab::Aliases,
        SettingsTab::Appearance,
        SettingsTab::Files,
        SettingsTab::Clipboard,
        SettingsTab::Extensions,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        let label = match self {
            SettingsTab::General => "General",
            SettingsTab::Aliases => "Aliases",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Files => "Files",
            SettingsTab::Clipboard => "Clipboard",
            SettingsTab::Extensions => "Extensions",
            SettingsTab::About => "About",
        };
        crate::i18n::tr(label)
    }

    pub fn glyph(self) -> &'static str {
        match self {
            SettingsTab::General => "G",
            SettingsTab::Aliases => "L",
            SettingsTab::Appearance => "A",
            SettingsTab::Files => "F",
            SettingsTab::Clipboard => "C",
            SettingsTab::Extensions => "E",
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
        let title = match self {
            SystemCommand::LockScreen => "Lock Screen",
            SystemCommand::Sleep => "Sleep",
            SystemCommand::EmptyTrash => "Empty Trash",
        };
        crate::i18n::tr(title)
    }

    pub fn subtitle(self) -> &'static str {
        let subtitle = match self {
            SystemCommand::LockScreen => "Lock this session",
            SystemCommand::Sleep => "Put the computer to sleep",
            SystemCommand::EmptyTrash => "Permanently delete items in the trash",
        };
        crate::i18n::tr(subtitle)
    }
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
    /// Put an image file back on the system clipboard.
    CopyImage(PathBuf),
    /// Put a list of files back on the system clipboard.
    CopyFiles(Vec<PathBuf>),
    /// Run a command declared by an installed extension.
    ExtensionCommand {
        extension_id: String,
        command_id: String,
        args: String,
        keyword: String,
    },
    /// Replace the search text (autocomplete / prompt a command argument).
    Autocomplete(String),
    Settings(Option<SettingsTab>),
    System(SystemCommand),
    /// Run a command through the platform shell after an explicit `>` prefix.
    RunShell(String),
    ClearClipboard,
    ReindexFiles,
    ReloadExtensions,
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
    /// Optional icon file for extension-provided icons (PNG/JPEG).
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
            Action::CopyImage(path) => Some(path.display().to_string()),
            Action::CopyFiles(files) => Some(
                files
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Action::ExtensionCommand { args, .. } if !args.is_empty() => Some(args.clone()),
            _ => self.path.as_ref().map(|path| path.display().to_string()),
        }
    }

    pub fn reveal_target(&self) -> Option<PathBuf> {
        self.path.clone().or_else(|| match &self.action {
            Action::OpenPath(path) | Action::Reveal(path) | Action::CopyImage(path) => {
                Some(path.clone())
            }
            Action::CopyFiles(files) => files.first().cloned(),
            _ => None,
        })
    }
}
