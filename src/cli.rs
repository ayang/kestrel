//! Command line entry points that work without a GUI.

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde_json::json;

use crate::config::Config;
use crate::fileindex::FileIndex;
use crate::platform::{apps, hotkey, open, paths};
use crate::search::core_search;
use crate::usage::UsageStore;
use crate::util::human_bytes;
use crate::workflows::engine::{run_action_chain, run_script_filter};
use crate::workflows::importer::import_alfred_workflow;
use crate::workflows::model::Object;
use crate::workflows::WorkflowManager;

pub const HELP: &str = r#"Kestrel — a fast, local-first launcher

USAGE:
    kestrel [--show]
    kestrel <command> [arguments]

GUI:
    (no arguments), --show     Show the launcher (starts it if needed)

COMMANDS:
    search <query>             Search apps, files and web actions in the terminal
    import <file>              Import an .alfredworkflow package
    import-native <file>       Import a Kestrel workflow.json from a directory
    list-workflows             List installed workflows and their state
    remove-workflow <id>       Remove an installed workflow
    run-workflow <id> [query]  Run a Script Filter or action chain and print the result
    doctor                     Print paths, indexes and environment diagnostics

OPTIONS:
    -V, --version              Print version information
    -h, --help                 Print this help

EXAMPLES:
    kestrel import ~/Downloads/Example.alfredworkflow
    kestrel run-workflow com.example.flow "hello world"
    kestrel search "budget"
"#;

/// Run a CLI command. Returns `Some(exit_code)` when the arguments were handled
/// without starting the GUI, or `None` when the launcher window should open.
pub fn run(args: &[String]) -> Option<i32> {
    if args.is_empty() {
        return None;
    }
    match args[0].as_str() {
        "--show" | "show" => None,
        "-V" | "--version" => {
            println!("kestrel {}", env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            Some(0)
        }
        "search" => Some(cmd_search(&args[1..])),
        "import" => Some(cmd_import(&args[1..])),
        "import-native" => Some(cmd_import_native(&args[1..])),
        "list-workflows" => Some(cmd_list_workflows()),
        "remove-workflow" => Some(cmd_remove_workflow(&args[1..])),
        "run-workflow" => Some(cmd_run_workflow(&args[1..])),
        "doctor" => Some(cmd_doctor()),
        other => {
            eprintln!("kestrel: unknown command `{other}`\n");
            eprintln!("{HELP}");
            Some(2)
        }
    }
}

fn cmd_search(args: &[String]) -> i32 {
    let query = args.join(" ");
    let config = Config::load();
    let apps = apps::scan_applications();
    let usage = UsageStore::load();
    let clipboard = crate::platform::clipboard::ClipboardHistory::load();
    let files = FileIndex::load_cache().unwrap_or_default();
    let result = core_search(
        &query,
        &config,
        &apps,
        &files,
        &usage,
        &clipboard,
        &config.snippets,
    );
    println!("{}", result.section);
    for (index, item) in result.items.iter().enumerate() {
        let badge = item.badge.as_deref().unwrap_or("");
        println!(
            "{:>2}. {:<10} {}  {}{}",
            index + 1,
            item.kind.label(),
            item.title,
            item.subtitle,
            if badge.is_empty() {
                String::new()
            } else {
                format!(" [{badge}]")
            }
        );
    }
    if result.items.is_empty() {
        println!("(no results)");
    }
    0
}

fn cmd_import(args: &[String]) -> i32 {
    let Some(file) = args.first() else {
        eprintln!("usage: kestrel import <file.alfredworkflow>");
        return 2;
    };
    let _ = paths::ensure_app_dirs();
    let path = PathBuf::from(file);
    match import_alfred_workflow(&path, &paths::workflows_dir()) {
        Ok(report) => {
            println!("Imported `{}`", report.workflow.name);
            println!("  id:       {}", report.workflow.id);
            println!("  version:  {}", report.workflow.version);
            println!("  location: {}", report.directory.display());
            println!("  files:    {}", report.files);
            println!("  triggers: {}", report.workflow.triggers.len());
            for trigger in &report.workflow.triggers {
                println!("    - {} → {}", trigger.keyword, trigger.target);
            }
            if let Some(manager) = apply_disabled_flag(&report) {
                eprintln!("warning: could not persist workflow state: {manager}");
            }
            for warning in &report.warnings {
                println!("  note: {warning}");
            }
            for unsupported in &report.unsupported {
                println!("  skipped: {unsupported}");
            }
            0
        }
        Err(error) => {
            eprintln!("kestrel: import failed: {error}");
            1
        }
    }
}

fn cmd_import_native(args: &[String]) -> i32 {
    let Some(source) = args.first() else {
        eprintln!("usage: kestrel import-native <directory containing workflow.json>");
        return 2;
    };
    let source = PathBuf::from(source);
    let manifest = if source.is_dir() {
        source.join("workflow.json")
    } else {
        source.clone()
    };
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("kestrel: cannot read {}: {error}", manifest.display());
            return 1;
        }
    };
    let mut workflow: crate::workflows::model::Workflow = match serde_json::from_str(&text) {
        Ok(workflow) => workflow,
        Err(error) => {
            eprintln!("kestrel: invalid workflow.json: {error}");
            return 1;
        }
    };
    if workflow.id.trim().is_empty() {
        workflow.id = crate::util::slugify(&workflow.name);
    }
    let messages = workflow.validate();
    if !messages.is_empty() {
        eprintln!(
            "kestrel: workflow validation found problems:\n  {}",
            messages.join("\n  ")
        );
        return 1;
    }
    let _ = paths::ensure_app_dirs();
    let target = paths::workflows_dir().join(crate::util::slugify(&workflow.id));
    if target.exists() {
        if let Err(error) = std::fs::remove_dir_all(&target) {
            eprintln!("kestrel: could not replace {}: {error}", target.display());
            return 1;
        }
    }
    let source_dir = if source.is_dir() {
        source
    } else {
        source.parent().unwrap_or(&source).to_path_buf()
    };
    if let Err(error) = copy_dir_contents(&source_dir, &target) {
        eprintln!("kestrel: could not copy workflow files: {error}");
        return 1;
    }
    workflow.dir = target.clone();
    let bytes = match serde_json::to_vec_pretty(&workflow) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("kestrel: could not serialize workflow: {error}");
            return 1;
        }
    };
    if let Err(error) = crate::util::atomic_write(&target.join("workflow.json"), &bytes) {
        eprintln!("kestrel: could not write manifest: {error}");
        return 1;
    }
    println!("Imported `{}` into {}", workflow.name, target.display());
    0
}

fn copy_dir_contents(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        let destination = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir_contents(&path, &destination)?;
        } else if path.is_file() && entry.file_name() != "workflow.json" {
            std::fs::copy(&path, &destination)?;
        }
    }
    Ok(())
}

fn apply_disabled_flag(report: &crate::workflows::importer::ImportReport) -> Option<String> {
    if !report.disabled {
        return None;
    }
    let mut manager = WorkflowManager::load();
    manager
        .set_enabled(&report.workflow.id, false)
        .err()
        .map(|error| error.to_string())
}

fn cmd_list_workflows() -> i32 {
    let manager = WorkflowManager::load();
    if manager.workflows.is_empty() {
        println!(
            "No workflows installed in {}",
            paths::workflows_dir().display()
        );
    }
    for workflow in &manager.workflows {
        println!(
            "{} {} {}",
            if manager.is_enabled(&workflow.id) {
                "[on ]"
            } else {
                "[off]"
            },
            workflow.id,
            workflow.name
        );
        println!(
            "      version {} · {} trigger{} · {}",
            workflow.version,
            workflow.triggers.len(),
            if workflow.triggers.len() == 1 {
                ""
            } else {
                "s"
            },
            workflow.dir.display()
        );
        for trigger in &workflow.triggers {
            println!(
                "      keyword `{}`{} → {}",
                trigger.keyword,
                if trigger.with_space {
                    " (with space)"
                } else {
                    ""
                },
                trigger.target
            );
        }
        for warning in &workflow.warnings {
            println!("      note: {warning}");
        }
    }
    for error in &manager.errors {
        eprintln!("kestrel: {error}");
    }
    0
}

fn cmd_remove_workflow(args: &[String]) -> i32 {
    let Some(id) = args.first() else {
        eprintln!("usage: kestrel remove-workflow <id>");
        return 2;
    };
    let mut manager = WorkflowManager::load();
    match manager.remove(id) {
        Ok(()) => {
            println!("Removed workflow {id}");
            0
        }
        Err(error) => {
            eprintln!("kestrel: {error}");
            1
        }
    }
}

fn cmd_run_workflow(args: &[String]) -> i32 {
    let Some(id) = args.first() else {
        eprintln!("usage: kestrel run-workflow <id> [query]");
        return 2;
    };
    let manager = WorkflowManager::load();
    let Some(workflow) = manager.by_id(id) else {
        eprintln!("kestrel: no workflow with id `{id}`");
        return 1;
    };
    let Some(first_trigger) = workflow.triggers.first() else {
        eprintln!("kestrel: workflow `{id}` has no triggers");
        return 1;
    };
    let mut query = args[1..].join(" ");
    if query.trim().is_empty() {
        query = first_trigger.keyword.clone();
    } else if !workflow.triggers.iter().any(|trigger| {
        let keyword = trigger.keyword.to_lowercase();
        let q = query.to_lowercase();
        q == keyword || q.starts_with(&format!("{keyword} "))
    }) {
        query = format!("{} {}", first_trigger.keyword, query);
    }
    let Some((trigger, rest)) = workflow.match_trigger(&query) else {
        eprintln!("kestrel: query `{query}` does not match a trigger");
        return 1;
    };
    let Some(object) = workflow.object(&trigger.target) else {
        eprintln!("kestrel: trigger target `{}` is missing", trigger.target);
        return 1;
    };
    match object {
        Object::ScriptFilter(_) => {
            let outcome = run_script_filter(
                workflow,
                &trigger.target,
                &rest,
                &std::collections::BTreeMap::new(),
            );
            let items = match workflow.object(&trigger.target) {
                Some(Object::ScriptFilter(filter)) if filter.filter_results => {
                    crate::search::filter_workflow_items(&outcome.items, &rest)
                        .into_iter()
                        .map(|(_, item)| item.clone())
                        .collect::<Vec<_>>()
                }
                _ => outcome.items.clone(),
            };
            let output = json!({
                "workflow": workflow.id,
                "filter": trigger.target,
                "query": rest,
                "items": items,
                "variables": outcome.variables,
                "error": outcome.error,
                "duration_ms": outcome.duration_ms,
                "logs": outcome.logs,
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".into())
            );
            if outcome.error.is_some() {
                1
            } else {
                0
            }
        }
        other => {
            if matches!(other, Object::ScriptFilter(_)) {
                unreachable!();
            }
            let args_vec = if rest.is_empty() {
                Vec::new()
            } else {
                vec![rest.clone()]
            };
            let outcome = run_action_chain(
                workflow,
                &trigger.target,
                &args_vec,
                &std::collections::BTreeMap::new(),
            );
            let effects: Vec<String> = outcome
                .effects
                .iter()
                .map(|effect| format!("{effect:?}"))
                .collect();
            let output = json!({
                "workflow": workflow.id,
                "query": rest,
                "dry_run": true,
                "effects": effects,
                "errors": outcome.errors,
                "logs": outcome.logs,
                "note": "CLI run-workflow does not apply effects; launch the GUI to action workflow results.",
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".into())
            );
            if outcome.errors.is_empty() {
                0
            } else {
                1
            }
        }
    }
}

fn cmd_doctor() -> i32 {
    println!("Kestrel {}", env!("CARGO_PKG_VERSION"));
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("config dir: {}", paths::config_dir().display());
    println!("data dir:   {}", paths::data_dir().display());
    println!("cache dir:  {}", paths::cache_dir().display());
    let config = Config::load();
    println!("hotkey: {}", hotkey::display_hotkey(&config.hotkey));
    for shell in ["sh", "bash", "zsh", "python3", "node", "notify-send"] {
        println!(
            "command {:<12} {}",
            shell,
            open::find_in_path(shell)
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "not found".into())
        );
    }
    let app_list = apps::scan_applications();
    println!("applications: {}", app_list.len());
    let manager = WorkflowManager::load();
    println!(
        "workflows: {} ({} triggers, {} errors)",
        manager.workflows.len(),
        manager.trigger_count(),
        manager.errors.len()
    );
    for error in &manager.errors {
        println!("  error: {error}");
    }
    match std::fs::metadata(paths::file_index_cache()) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            println!(
                "file index cache: {} ({} bytes, modified {})",
                paths::file_index_cache().display(),
                human_bytes(meta.len()),
                if modified == 0 {
                    "unknown".into()
                } else {
                    format!("{modified} (unix)")
                }
            );
        }
        Err(_) => println!("file index cache: not built yet"),
    }
    let clipboard = crate::platform::clipboard::ClipboardHistory::load();
    println!(
        "clipboard history: {} clips, collection {}",
        clipboard.items.len(),
        if config.clipboard_enabled {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!("snippets: {}", config.snippets.len());
    0
}

/// Shared helper for tests and CLI output.
pub fn describe_item(item: &crate::model::LauncherItem) -> String {
    format!("{} — {}", item.title, item.subtitle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_lists_commands() {
        assert!(HELP.contains("import"));
        assert!(HELP.contains("run-workflow"));
    }

    #[test]
    fn no_args_means_gui() {
        assert!(run(&[]).is_none());
        assert!(run(&["--show".to_string()]).is_none());
    }

    #[test]
    fn version_is_handled_without_gui() {
        assert_eq!(run(&["--version".to_string()]), Some(0));
    }
}
