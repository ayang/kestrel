//! Workflow model, loader and plugin manager.
//!
//! Kestrel workflows are small declarative graphs. A keyword trigger invokes a
//! Script Filter that emits Alfred-compatible JSON items; selecting an item runs
//! connected actions (scripts, URL opening, clipboard or notifications). The
//! importer translates a useful subset of Alfred `.alfredworkflow` packages into
//! this native format.

pub mod engine;
pub mod importer;
pub mod model;

pub use model::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::paths;
use crate::util::atomic_write;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct WorkflowState {
    #[serde(default)]
    disabled: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkflowManager {
    pub workflows: Vec<Workflow>,
    pub errors: Vec<String>,
    disabled: BTreeSet<String>,
}

impl WorkflowManager {
    /// Load all workflows and persisted enable/disable state.
    pub fn load() -> Self {
        let mut manager = Self::default();
        manager.reload();
        manager
    }

    pub fn reload(&mut self) {
        self.workflows.clear();
        self.errors.clear();
        self.disabled = fs::read_to_string(paths::workflow_state_file())
            .ok()
            .and_then(|text| serde_json::from_str::<WorkflowState>(&text).ok())
            .map(|state| state.disabled)
            .unwrap_or_default();
        let directory = paths::workflows_dir();
        let _ = fs::create_dir_all(&directory);
        let mut dirs: Vec<PathBuf> = match fs::read_dir(&directory) {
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
                    .push(format!("Could not read {}: {error}", directory.display()));
                return;
            }
        };
        dirs.sort();
        let mut seen_ids = BTreeSet::new();
        for dir in dirs {
            let manifest = dir.join("workflow.json");
            let text = match fs::read_to_string(&manifest) {
                Ok(text) => text,
                Err(error) => {
                    self.errors.push(format!(
                        "{}: cannot read workflow.json ({error})",
                        dir.display()
                    ));
                    continue;
                }
            };
            let mut workflow: Workflow = match serde_json::from_str(&text) {
                Ok(workflow) => workflow,
                Err(error) => {
                    self.errors.push(format!(
                        "{}: invalid workflow.json ({error})",
                        dir.display()
                    ));
                    continue;
                }
            };
            workflow.dir = dir.clone();
            if workflow.id.trim().is_empty() {
                workflow.id = dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(crate::util::slugify)
                    .unwrap_or_else(|| "workflow".to_string());
            }
            let messages = workflow.validate();
            workflow.warnings.extend(messages.iter().cloned());
            for message in messages {
                self.errors.push(format!("{}: {message}", workflow.name));
            }
            if !seen_ids.insert(workflow.id.clone()) {
                self.errors.push(format!(
                    "Duplicate workflow id `{}`; skipping {}",
                    workflow.id,
                    dir.display()
                ));
                continue;
            }
            self.workflows.push(workflow);
        }
        self.workflows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    fn save_state(&self) -> std::io::Result<()> {
        let state = WorkflowState {
            disabled: self.disabled.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&state).map_err(std::io::Error::other)?;
        atomic_write(&paths::workflow_state_file(), &bytes)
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

    pub fn by_id(&self, id: &str) -> Option<&Workflow> {
        self.workflows.iter().find(|workflow| workflow.id == id)
    }

    /// The first enabled workflow with a matching keyword trigger.
    pub fn match_trigger(&self, query: &str) -> Option<(&Workflow, Trigger, String)> {
        for workflow in &self.workflows {
            if !self.is_enabled(&workflow.id) {
                continue;
            }
            if let Some((trigger, rest)) = workflow.match_trigger(query) {
                return Some((workflow, trigger, rest));
            }
        }
        None
    }

    /// Remove a workflow directory. Only directories directly below Kestrel's
    /// workflows directory can be removed.
    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let workflow = self
            .by_id(id)
            .cloned()
            .ok_or_else(|| "Workflow not found".to_string())?;
        let root = paths::workflows_dir();
        let dir = &workflow.dir;
        if !dir.starts_with(&root) || dir == &root || !dir.is_dir() {
            return Err("Refusing to remove a directory outside the workflow store".into());
        }
        fs::remove_dir_all(dir).map_err(|error| format!("Could not remove workflow: {error}"))?;
        self.disabled.remove(id);
        let _ = self.save_state();
        self.reload();
        Ok(())
    }

    /// Total trigger count across enabled workflows, used by the settings UI.
    pub fn trigger_count(&self) -> usize {
        self.workflows
            .iter()
            .map(|workflow| workflow.triggers.len())
            .sum()
    }

    pub fn workflows_dir() -> PathBuf {
        paths::workflows_dir()
    }
}

/// Load one workflow manifest from a directory without installing it.
pub fn load_manifest_from_dir(dir: &Path) -> Result<Workflow, String> {
    let text = fs::read_to_string(dir.join("workflow.json"))
        .map_err(|error| format!("Cannot read workflow.json: {error}"))?;
    let mut workflow: Workflow =
        serde_json::from_str(&text).map_err(|error| format!("Invalid workflow.json: {error}"))?;
    workflow.dir = dir.to_path_buf();
    let messages = workflow.validate();
    workflow.warnings.extend(messages);
    Ok(workflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_trigger_prefers_longest_keyword() {
        let mut workflow = Workflow::new("demo", "Demo");
        workflow
            .objects
            .insert("action".into(), Object::Copy(CopyText { text: "x".into() }));
        for keyword in ["go", "go fast"] {
            workflow.triggers.push(Trigger {
                keyword: keyword.into(),
                title: String::new(),
                subtitle: String::new(),
                target: "action".into(),
                with_space: true,
            });
        }
        let (trigger, rest) = workflow.match_trigger("go fast please").unwrap();
        assert_eq!(trigger.keyword, "go fast");
        assert_eq!(rest, "please");
    }
}
