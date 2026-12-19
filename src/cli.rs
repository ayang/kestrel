//! Command line entry points that work without a GUI.

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde_json::json;

use crate::config::Config;
use crate::extensions::engine::{self, Effect};
use crate::extensions::presets::{self, PresetTarget};
use crate::extensions::ExtensionManager;
use crate::fileindex::FileIndex;
use crate::platform::apps::{self, AppEntry};
use crate::platform::{hotkey, open, paths};
use crate::search::core_search;
use crate::usage::UsageStore;
use crate::util::human_bytes;

pub const HELP: &str = r#"Kestrel — a fast, local-first launcher

USAGE:
    kestrel [--show]
    kestrel <command> [arguments]

GUI:
    (no arguments), --show     Show the launcher (starts it if needed)

COMMANDS:
    search <query>             Search apps, files, extensions and web actions in the terminal
    list-presets               List built-in preset extensions
    install-preset <preset>    Install a built-in preset extension and enable it
    install-extension <dir>    Install an extension directory (disabled unless --enabled)
    list-extensions            List installed extensions and their state
    remove-extension <id>      Remove an installed extension
    run-extension <id> [command] [query] [--dry-run]
                               Run an extension command and print the result
    doctor                     Print paths, indexes and environment diagnostics

OPTIONS:
    -V, --version              Print version information
    -h, --help                 Print this help

EXAMPLES:
    kestrel install-preset deepseek
    kestrel install-extension examples/extensions/text-tools --enabled
    kestrel run-extension ai.deepseek open "hello world" --dry-run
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
        "list-presets" => Some(cmd_list_presets()),
        "install-preset" => Some(cmd_install_preset(&args[1..])),
        "install-extension" => Some(cmd_install_extension(&args[1..])),
        "list-extensions" => Some(cmd_list_extensions()),
        "remove-extension" => Some(cmd_remove_extension(&args[1..])),
        "run-extension" => Some(cmd_run_extension(&args[1..])),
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
    let apps = apps::scan_applications(&config.app_dirs);
    let usage = UsageStore::load();
    let clipboard = crate::platform::clipboard::ClipboardHistory::load();
    let files = FileIndex::load_cache().unwrap_or_default();
    let extensions = ExtensionManager::load();
    let result = crate::search::extension_search(&query, &extensions, config.max_results)
        .unwrap_or_else(|| {
            core_search(
                &query,
                &config,
                &apps,
                &files,
                &usage,
                &clipboard,
                &config.snippets,
            )
        });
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

fn cmd_list_presets() -> i32 {
    let manager = ExtensionManager::load();
    println!("Built-in extension presets:");
    for preset in presets::builtin_presets() {
        let installed = manager.by_id(preset.id).is_some();
        let target = match preset.target {
            PresetTarget::Url(url) => format!("url {url}"),
            PresetTarget::App(app) => format!("app {app}"),
        };
        println!(
            "  {:<24} {:<18} keywords: {:<18} {}{}",
            preset.id,
            preset.name,
            preset.keywords.join(", "),
            target,
            if installed { "  [installed]" } else { "" }
        );
    }
    0
}

fn cmd_install_preset(args: &[String]) -> i32 {
    let Some(query) = args.first() else {
        eprintln!("usage: kestrel install-preset <preset-id|name|keyword>");
        return 2;
    };
    let Some(preset) = presets::find_preset(query) else {
        eprintln!("kestrel: no preset matches `{query}` (try `kestrel list-presets`)");
        return 1;
    };
    let _ = paths::ensure_app_dirs();
    let mut manager = ExtensionManager::load();
    match manager.install_manifest(preset.manifest(), true) {
        Ok(target) => {
            println!(
                "Installed preset `{}` ({}) into {}",
                preset.name,
                preset.id,
                target.display()
            );
            0
        }
        Err(error) => {
            eprintln!("kestrel: install failed: {error}");
            1
        }
    }
}

fn cmd_install_extension(args: &[String]) -> i32 {
    let mut enabled = false;
    let mut source: Option<&String> = None;
    for arg in args {
        match arg.as_str() {
            "--enabled" => enabled = true,
            _ if source.is_none() => source = Some(arg),
            _ => {}
        }
    }
    let Some(source) = source else {
        eprintln!("usage: kestrel install-extension <directory> [--enabled]");
        return 2;
    };
    let _ = paths::ensure_app_dirs();
    let mut manager = ExtensionManager::load();
    match manager.install_directory(&PathBuf::from(source), enabled) {
        Ok(target) => {
            println!(
                "Installed extension into {} ({})",
                target.display(),
                if enabled { "enabled" } else { "disabled" }
            );
            0
        }
        Err(error) => {
            eprintln!("kestrel: install failed: {error}");
            1
        }
    }
}

fn cmd_list_extensions() -> i32 {
    let manager = ExtensionManager::load();
    if manager.extensions.is_empty() {
        println!(
            "No extensions installed in {}",
            paths::extensions_dir().display()
        );
    }
    for extension in &manager.extensions {
        println!(
            "{} {} {}",
            if manager.is_enabled(&extension.id) {
                "[on ]"
            } else {
                "[off]"
            },
            extension.id,
            extension.name
        );
        println!(
            "      version {} · {} command{} · permissions: {} · {}",
            extension.version,
            extension.commands.len(),
            if extension.commands.len() == 1 {
                ""
            } else {
                "s"
            },
            if extension.permissions.is_empty() {
                "none".to_string()
            } else {
                extension.permissions.join(", ")
            },
            extension.dir.display()
        );
        for command in &extension.commands {
            let keywords = extension.command_keywords(command);
            let kind = if let Some(handler) = &command.handler {
                format!("handler:{handler}")
            } else {
                command
                    .actions
                    .iter()
                    .map(|action| action.kind_label())
                    .collect::<Vec<_>>()
                    .join(" -> ")
            };
            println!(
                "      command {} · {} · keywords: {} · input: {} · {}",
                command.id,
                command.name,
                if keywords.is_empty() {
                    "(none)".to_string()
                } else {
                    keywords.join(", ")
                },
                match command.input {
                    crate::extensions::InputMode::Required => "required",
                    crate::extensions::InputMode::Optional => "optional",
                    crate::extensions::InputMode::None => "none",
                },
                kind
            );
        }
        for warning in &extension.warnings {
            println!("      note: {warning}");
        }
    }
    for error in &manager.errors {
        eprintln!("kestrel: {error}");
    }
    0
}

fn cmd_remove_extension(args: &[String]) -> i32 {
    let Some(id) = args.first() else {
        eprintln!("usage: kestrel remove-extension <id>");
        return 2;
    };
    let mut manager = ExtensionManager::load();
    match manager.remove(id) {
        Ok(()) => {
            println!("Removed extension {id}");
            0
        }
        Err(error) => {
            eprintln!("kestrel: {error}");
            1
        }
    }
}

fn apply_effect(effect: &Effect, apps: &[AppEntry]) -> Result<(), String> {
    match effect {
        Effect::Copy(text) => {
            let mut clipboard = arboard::Clipboard::new()
                .map_err(|error| format!("Clipboard is unavailable: {error}"))?;
            clipboard
                .set_text(text.clone())
                .map_err(|error| format!("Could not write to clipboard: {error}"))
        }
        Effect::OpenUrl(url) => open::open_url(url),
        Effect::OpenPath(path) => {
            open::open_path(&crate::util::expand_tilde(&path.to_string_lossy()))
        }
        Effect::LaunchApp {
            app,
            program,
            args,
            cwd,
        } => match engine::resolve_launch(
            app.as_deref(),
            program.as_deref(),
            args,
            cwd.as_deref(),
            apps,
        )? {
            engine::LaunchTarget::Launch { program, args, cwd } => {
                open::launch(&program, &args, cwd.as_deref())
            }
            engine::LaunchTarget::OpenPath(path) => open::open_path(&path),
        },
        Effect::Notify { .. } => Ok(()),
    }
}

fn cmd_run_extension(args: &[String]) -> i32 {
    let mut dry_run = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "--dry-run" {
            dry_run = true;
        } else {
            positional.push(arg.clone());
        }
    }
    let Some(id) = positional.first() else {
        eprintln!("usage: kestrel run-extension <id> [command-id] [query] [--dry-run]");
        return 2;
    };
    let manager = ExtensionManager::load();
    let Some(extension) = manager.by_id(id) else {
        eprintln!("kestrel: no extension with id `{id}`");
        return 1;
    };
    let rest = &positional[1..];
    let (command, query) =
        if let Some(candidate) = rest.first().and_then(|value| extension.command(value)) {
            (candidate.clone(), rest[1..].join(" "))
        } else if extension.commands.len() == 1 {
            (extension.commands[0].clone(), rest.join(" "))
        } else if rest.is_empty() {
            eprintln!(
                "kestrel: extension `{id}` has multiple commands; specify one: {}",
                extension
                    .commands
                    .iter()
                    .map(|command| command.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return 2;
        } else {
            (extension.commands[0].clone(), rest.join(" "))
        };
    let keyword = extension
        .command_primary_keyword(&command)
        .or_else(|| extension.keywords.first().cloned())
        .unwrap_or_default();
    if !manager.is_enabled(&extension.id) {
        eprintln!("warning: extension `{}` is disabled", extension.id);
    }
    let outcome = engine::run_command(&extension, &command, &query, &keyword);
    let mut errors = outcome.errors.clone();
    if !dry_run && errors.is_empty() {
        let config = Config::load();
        let apps = apps::scan_applications(&config.app_dirs);
        for effect in &outcome.effects {
            if let Err(error) = apply_effect(effect, &apps) {
                errors.push(error);
            }
        }
    }
    let output = json!({
        "extension": extension.id,
        "command": command.id,
        "query": query,
        "dry_run": dry_run,
        "effects": outcome.effects.iter().map(Effect::describe).collect::<Vec<_>>(),
        "message": outcome.message,
        "logs": outcome.logs,
        "errors": errors,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".into())
    );
    if errors.is_empty() {
        0
    } else {
        1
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
    let app_list = apps::scan_applications(&config.app_dirs);
    println!("applications: {}", app_list.len());
    let manager = ExtensionManager::load();
    println!(
        "extensions: {} ({} commands, {} errors)",
        manager.extensions.len(),
        manager.command_count(),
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
        assert!(HELP.contains("install-preset"));
        assert!(HELP.contains("run-extension"));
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
