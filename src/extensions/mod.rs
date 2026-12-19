//! Kestrel extensions: user-installable command bundles with declarative
//! actions or optional embedded JavaScript handlers.

pub mod engine;
pub mod model;
pub mod presets;
pub mod script;

pub use model::{match_keyword, ActionSpec, Command, Extension, InputMode};

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::paths;
use crate::util::atomic_write;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ExtensionState {
    #[serde(default)]
    disabled: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub enum ExtensionQuery {
    Command {
        extension: Extension,
        command: Command,
        args: String,
        keyword: String,
    },
    Menu {
        extension: Extension,
        commands: Vec<Command>,
        filter: String,
    },
}

#[derive(Clone, Debug, Default)]
pub struct ExtensionManager {
    pub extensions: Vec<Extension>,
    pub errors: Vec<String>,
    disabled: BTreeSet<String>,
}

#[derive(Clone)]
enum Candidate {
    Command {
        keyword: String,
        extension: Extension,
        command: Command,
        args: String,
    },
    Menu {
        keyword: String,
        extension: Extension,
        commands: Vec<Command>,
        filter: String,
    },
}

impl Candidate {
    fn keyword_len(&self) -> usize {
        match self {
            Candidate::Command { keyword, .. } | Candidate::Menu { keyword, .. } => {
                keyword.chars().count()
            }
        }
    }

    fn is_command(&self) -> bool {
        matches!(self, Candidate::Command { .. })
    }
}

impl ExtensionManager {
    pub fn load() -> Self {
        let mut manager = Self::load_from_dir(&paths::extensions_dir());
        manager.disabled = fs::read_to_string(paths::extension_state_file())
            .ok()
            .and_then(|text| serde_json::from_str::<ExtensionState>(&text).ok())
            .map(|state| state.disabled)
            .unwrap_or_default();
        manager
    }

    pub fn load_from_dir(root: &Path) -> Self {
        let mut manager = Self::default();
        manager.reload_from(root);
        manager
    }

    pub fn reload(&mut self) {
        let disabled = self.disabled.clone();
        self.reload_from(&paths::extensions_dir());
        self.disabled = disabled;
    }

    fn reload_from(&mut self, root: &Path) {
        self.extensions.clear();
        self.errors.clear();
        let _ = fs::create_dir_all(root);
        let mut dirs: Vec<PathBuf> = match fs::read_dir(root) {
            Ok(read_dir) => read_dir
                .flatten()
                .filter_map(|entry| {
                    let file_type = entry.file_type().ok()?;
                    if file_type.is_dir() && !file_type.is_symlink() {
                        Some(entry.path())
                    } else {
                        None
                    }
                })
                .collect(),
            Err(error) => {
                self.errors
                    .push(format!("Could not read {}: {error}", root.display()));
                return;
            }
        };
        dirs.sort();
        let mut seen_ids = BTreeSet::new();
        for dir in dirs {
            let manifest = dir.join("extension.json");
            let text = match fs::read_to_string(&manifest) {
                Ok(text) => text,
                Err(error) => {
                    self.errors.push(format!(
                        "{}: cannot read extension.json ({error})",
                        dir.display()
                    ));
                    continue;
                }
            };
            let mut extension: Extension = match serde_json::from_str(&text) {
                Ok(extension) => extension,
                Err(error) => {
                    self.errors.push(format!(
                        "{}: invalid extension.json ({error})",
                        dir.display()
                    ));
                    continue;
                }
            };
            extension.dir = dir.clone();
            let messages = extension.validate();
            for message in &messages {
                self.errors.push(format!("{}: {message}", extension.name));
            }
            extension.warnings.extend(messages);
            if let Some(main) = &extension.main {
                if !dir.join(main).is_file() {
                    let message = format!("Main script `{main}` was not found");
                    self.errors.push(format!("{}: {message}", extension.name));
                    extension.warnings.push(message);
                }
            }
            if !extension.is_usable() {
                self.errors.push(format!(
                    "{}: extension is not usable and was skipped",
                    dir.display()
                ));
                continue;
            }
            if !seen_ids.insert(extension.id.clone()) {
                self.errors.push(format!(
                    "Duplicate extension id `{}`; skipping {}",
                    extension.id,
                    dir.display()
                ));
                continue;
            }
            self.extensions.push(extension);
        }
        self.extensions.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    fn save_state(&self) -> std::io::Result<()> {
        let state = ExtensionState {
            disabled: self.disabled.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&state).map_err(std::io::Error::other)?;
        atomic_write(&paths::extension_state_file(), &bytes)
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> std::io::Result<()> {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_string());
        }
        self.save_state()
    }

    pub fn by_id(&self, id: &str) -> Option<&Extension> {
        self.extensions
            .iter()
            .find(|extension| extension.id.eq_ignore_ascii_case(id))
    }

    pub fn command_count(&self) -> usize {
        self.extensions
            .iter()
            .map(|extension| extension.commands.len())
            .sum()
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let extension = self
            .by_id(id)
            .cloned()
            .ok_or_else(|| "Extension not found".to_string())?;
        let root = paths::extensions_dir();
        let dir = &extension.dir;
        if !dir.starts_with(&root) || dir == &root || !dir.is_dir() {
            return Err("Refusing to remove a directory outside the extension store".into());
        }
        fs::remove_dir_all(dir).map_err(|error| format!("Could not remove extension: {error}"))?;
        self.disabled.remove(&extension.id);
        let _ = self.save_state();
        self.reload();
        Ok(())
    }

    pub fn install_manifest(
        &mut self,
        mut extension: Extension,
        enabled: bool,
    ) -> Result<PathBuf, String> {
        let messages = extension.validate();
        if !messages.is_empty() {
            return Err(format!("Invalid extension: {}", messages.join("; ")));
        }
        let _ = paths::ensure_app_dirs();
        let target = paths::extensions_dir().join(crate::util::slugify(&extension.id));
        if target.exists() {
            fs::remove_dir_all(&target)
                .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
        }
        fs::create_dir_all(&target)
            .map_err(|error| format!("Could not create {}: {error}", target.display()))?;
        let bytes = serde_json::to_vec_pretty(&extension)
            .map_err(|error| format!("Could not serialize extension: {error}"))?;
        atomic_write(&target.join("extension.json"), &bytes)
            .map_err(|error| format!("Could not write extension.json: {error}"))?;
        let id = extension.id.clone();
        self.reload();
        if let Err(error) = self.set_enabled(&id, enabled) {
            return Err(format!(
                "Extension installed but state could not be saved: {error}"
            ));
        }
        Ok(target)
    }

    pub fn install_directory(&mut self, source: &Path, enabled: bool) -> Result<PathBuf, String> {
        let manifest_path = if source.is_dir() {
            source.join("extension.json")
        } else {
            source.to_path_buf()
        };
        let text = fs::read_to_string(&manifest_path)
            .map_err(|error| format!("Cannot read {}: {error}", manifest_path.display()))?;
        let mut extension: Extension = serde_json::from_str(&text)
            .map_err(|error| format!("Invalid extension.json: {error}"))?;
        let messages = extension.validate();
        if !messages.is_empty() {
            return Err(format!("Invalid extension: {}", messages.join("; ")));
        }
        let source_dir = if source.is_dir() {
            source.to_path_buf()
        } else {
            source
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        let _ = paths::ensure_app_dirs();
        let target = paths::extensions_dir().join(crate::util::slugify(&extension.id));
        if target.exists() {
            fs::remove_dir_all(&target)
                .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
        }
        copy_dir_contents(&source_dir, &target)
            .map_err(|error| format!("Could not copy extension files: {error}"))?;
        extension.dir = target.clone();
        let id = extension.id.clone();
        self.reload();
        if let Err(error) = self.set_enabled(&id, enabled) {
            return Err(format!(
                "Extension installed but state could not be saved: {error}"
            ));
        }
        Ok(target)
    }

    pub fn match_query(&self, query: &str) -> Option<ExtensionQuery> {
        let query = query.trim();
        if query.is_empty() {
            return None;
        }
        let mut best: Option<Candidate> = None;
        for extension in &self.extensions {
            if !self.is_enabled(&extension.id) {
                continue;
            }
            for command in &extension.commands {
                let mut keywords = extension.command_keywords(command);
                if extension.commands.len() == 1 {
                    keywords.extend(extension.keywords.iter().cloned());
                }
                for keyword in keywords {
                    let Some(args) = match_keyword(query, &keyword) else {
                        continue;
                    };
                    let candidate = Candidate::Command {
                        keyword: keyword.clone(),
                        extension: extension.clone(),
                        command: command.clone(),
                        args,
                    };
                    // Longer keywords win; on equal length commands beat menus;
                    // otherwise keep the earlier extension in display order.
                    let better = match &best {
                        None => true,
                        Some(current) => {
                            let len = candidate.keyword_len();
                            let current_len = current.keyword_len();
                            len > current_len
                                || (len == current_len
                                    && candidate.is_command()
                                    && !current.is_command())
                        }
                    };
                    if better {
                        best = Some(candidate);
                    }
                }
            }
            if extension.commands.len() > 1 {
                for keyword in &extension.keywords {
                    let Some(rest) = match_keyword(query, keyword) else {
                        continue;
                    };
                    let mut commands = extension.commands.clone();
                    if !rest.trim().is_empty() {
                        let needle = rest.to_lowercase();
                        let mut scored: Vec<(f32, Command)> = commands
                            .into_iter()
                            .filter_map(|command| {
                                let haystack = format!(
                                    "{} {} {}",
                                    command.name,
                                    command.description,
                                    command.keywords.join(" ")
                                )
                                .to_lowercase();
                                crate::fuzzy::score_terms(&needle, &haystack)
                                    .map(|score| (score, command))
                            })
                            .collect();
                        scored.sort_by(|(a, _), (b, _)| {
                            b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal)
                        });
                        commands = scored.into_iter().map(|(_, command)| command).collect();
                    }
                    let candidate = Candidate::Menu {
                        keyword: keyword.clone(),
                        extension: extension.clone(),
                        commands,
                        filter: rest,
                    };
                    let better = match &best {
                        None => true,
                        Some(current) => {
                            let len = candidate.keyword_len();
                            let current_len = current.keyword_len();
                            len > current_len || (len == current_len && !current.is_command())
                        }
                    };
                    if better {
                        best = Some(candidate);
                    }
                }
            }
        }
        best.map(|candidate| match candidate {
            Candidate::Command {
                keyword,
                extension,
                command,
                args,
            } => ExtensionQuery::Command {
                extension,
                command,
                args,
                keyword,
            },
            Candidate::Menu {
                extension,
                commands,
                filter,
                ..
            } => ExtensionQuery::Menu {
                extension,
                commands,
                filter,
            },
        })
    }
}

fn copy_dir_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        let destination = to.join(entry.file_name());
        if path.is_dir() {
            if entry.file_name() == "__pycache__" || entry.file_name() == ".git" {
                continue;
            }
            copy_dir_contents(&path, &destination)?;
        } else if path.is_file() {
            fs::copy(&path, &destination)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn multi_command_extension() -> Extension {
        Extension {
            id: "tools.pdf".into(),
            name: "PDF Tools".into(),
            keywords: vec!["pdf".into()],
            permissions: vec!["notify".into()],
            commands: vec![
                Command {
                    id: "read".into(),
                    name: "Read PDF".into(),
                    description: "Extract text".into(),
                    keywords: vec!["pdf read".into()],
                    input: InputMode::Required,
                    actions: vec![ActionSpec::Notify {
                        title: "read".into(),
                        text: String::new(),
                    }],
                    handler: None,
                    ..Default::default()
                },
                Command {
                    id: "write".into(),
                    name: "Write PDF".into(),
                    description: "Create a PDF".into(),
                    keywords: vec!["pdf write".into()],
                    input: InputMode::Required,
                    actions: vec![ActionSpec::Notify {
                        title: "write".into(),
                        text: String::new(),
                    }],
                    handler: None,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn matches_direct_commands_and_command_menu() {
        let manager = ExtensionManager {
            extensions: vec![multi_command_extension()],
            ..Default::default()
        };
        match manager.match_query("pdf read file.pdf").unwrap() {
            ExtensionQuery::Command {
                command,
                args,
                keyword,
                ..
            } => {
                assert_eq!(command.id, "read");
                assert_eq!(args, "file.pdf");
                assert_eq!(keyword, "pdf read");
            }
            other => panic!("unexpected {other:?}"),
        }
        match manager.match_query("pdf").unwrap() {
            ExtensionQuery::Menu { commands, .. } => {
                assert_eq!(commands.len(), 2);
            }
            other => panic!("unexpected {other:?}"),
        }
        match manager.match_query("pdf write").unwrap() {
            ExtensionQuery::Command { command, .. } => assert_eq!(command.id, "write"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn command_completion_helpers_filter_by_prefix() {
        let mut extension = multi_command_extension();
        extension.commands[0].completions =
            vec!["hello".into(), "help".into(), "world".into()];
        let command = &extension.commands[0];
        assert_eq!(
            extension.first_completion(command, "h").as_deref(),
            Some("hello")
        );
        assert_eq!(
            extension.completions_for(command, "h", 6),
            vec!["hello".to_string(), "help".to_string()]
        );
        assert!(extension.completions_for(command, "zzz", 6).is_empty());
    }
}
