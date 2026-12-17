//! Import a practical subset of Alfred `.alfredworkflow` packages.
//!
//! The archive is extracted into Kestrel's own workflow store and `info.plist`
//! is translated into the native `workflow.json` graph. Unsupported object types
//! (AppleScript, GUI objects, hotkey triggers, …) are reported explicitly rather
//! than silently faked.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use plist::Value;
use zip::ZipArchive;

use crate::platform::open;
use crate::util::{atomic_write, expand_tilde, slugify};

use super::model::{
    ArgumentMode, CommandSpec, CopyText, InputMode, Notify, Object, OpenPath, OpenUrl, RunScript,
    ScriptFilter, Trigger, Workflow,
};

const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 5_000;

#[derive(Clone, Debug)]
pub struct ImportReport {
    pub workflow: Workflow,
    pub directory: PathBuf,
    pub files: usize,
    pub unsupported: Vec<String>,
    pub warnings: Vec<String>,
    /// Top-level `disabled` flag in the source workflow.
    pub disabled: bool,
}

/// Import an Alfred workflow archive into `workflows_root`. An existing copy
/// with the same id is replaced, mirroring Alfred's update-on-import behaviour.
pub fn import_alfred_workflow(
    archive_path: &Path,
    workflows_root: &Path,
) -> Result<ImportReport, String> {
    let bytes = fs::read(archive_path)
        .map_err(|error| format!("Could not read {}: {error}", archive_path.display()))?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err("Workflow archive is larger than 256 MiB".into());
    }
    let source_name = archive_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workflow.alfredworkflow")
        .to_string();
    import_alfred_bytes(&bytes, &source_name, workflows_root)
}

/// Import from bytes. Useful for tests and for drag-and-drop integrations.
pub fn import_alfred_bytes(
    bytes: &[u8],
    source_name: &str,
    workflows_root: &Path,
) -> Result<ImportReport, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| format!("Not a valid workflow archive: {error}"))?;
    let plist_bytes = read_plist(&mut archive)?;
    let plist = Value::from_reader(Cursor::new(plist_bytes.as_slice()))
        .map_err(|error| format!("Invalid info.plist: {error}"))?;
    let root = plist
        .as_dictionary()
        .ok_or_else(|| "info.plist root is not a dictionary".to_string())?;

    let (mut workflow, unsupported_types, raw_connections) = translate_plist(root, workflows_root)?;
    let mut warnings = Vec::new();
    let mut unsupported = Vec::new();
    for (kind, count) in unsupported_types {
        unsupported.push(format!(
            "{kind} ({count} object{})",
            if count == 1 { "" } else { "s" }
        ));
    }
    if !unsupported.is_empty() {
        warnings.push(format!(
            "{} source object type(s) were not translated and will be ignored",
            unsupported.len()
        ));
    }
    workflow.source = Some(format!("alfredworkflow:{source_name}"));
    workflow.warnings.extend(warnings.iter().cloned());

    let existing_disabled = false;
    let disabled = root
        .get("disabled")
        .and_then(Value::as_boolean)
        .unwrap_or(existing_disabled);
    let _ = raw_connections;

    let id = if workflow.id.trim().is_empty() {
        slugify(workflow.name.as_str())
    } else {
        workflow.id.clone()
    };
    fs::create_dir_all(workflows_root)
        .map_err(|error| format!("Could not create {}: {error}", workflows_root.display()))?;
    let dir_name = slugify(&id);
    let target = workflows_root.join(&dir_name);
    if target != workflows_root && target.starts_with(workflows_root) && target.exists() {
        fs::remove_dir_all(&target).map_err(|error| {
            format!(
                "Could not replace existing workflow {}: {error}",
                target.display()
            )
        })?;
    }
    fs::create_dir_all(&target)
        .map_err(|error| format!("Could not create {}: {error}", target.display()))?;
    let files = extract_archive(bytes, &target).inspect_err(|_| {
        let _ = fs::remove_dir_all(&target);
    })?;

    workflow.id = id;
    workflow.dir = target.clone();
    let validation_messages = workflow.validate();
    workflow
        .warnings
        .extend(validation_messages.iter().cloned());
    let manifest_bytes = serde_json::to_vec_pretty(&workflow)
        .map_err(|error| format!("Could not serialize workflow: {error}"))?;
    atomic_write(&target.join("workflow.json"), &manifest_bytes)
        .map_err(|error| format!("Could not write workflow.json: {error}"))?;

    Ok(ImportReport {
        workflow,
        directory: target,
        files,
        unsupported,
        warnings,
        disabled,
    })
}

fn read_plist(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Result<Vec<u8>, String> {
    let mut index = None;
    for candidate in 0..archive.len() {
        let entry = archive
            .by_index(candidate)
            .map_err(|error| error.to_string())?;
        let name = entry.name().replace('\\', "/");
        if name.eq_ignore_ascii_case("info.plist") || name.eq_ignore_ascii_case("./info.plist") {
            index = Some(candidate);
            break;
        }
    }
    let index = index.ok_or_else(|| "Archive does not contain an info.plist".to_string())?;
    let entry = archive.by_index(index).map_err(|error| error.to_string())?;
    if entry.size() > 8 * 1024 * 1024 {
        return Err("info.plist is unreasonably large".into());
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Could not read info.plist: {error}"))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("info.plist is unreasonably large".into());
    }
    Ok(bytes)
}

fn extract_archive(bytes: &[u8], target: &Path) -> Result<usize, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut total = 0u64;
    let mut files = 0usize;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let raw_name = entry.name().to_string();
        let normalized = raw_name.replace('\\', "/");
        if normalized.starts_with("__MACOSX/") || normalized.ends_with(".DS_Store") {
            continue;
        }
        let Some(relative) = entry.enclosed_name() else {
            return Err(format!("Archive contains an unsafe path: {raw_name}"));
        };
        total = total.saturating_add(entry.size());
        if total > MAX_ARCHIVE_BYTES {
            return Err("Workflow expands to more than 256 MiB".into());
        }
        let destination = target.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
            continue;
        }
        files += 1;
        if files > MAX_FILES {
            return Err("Workflow contains too many files".into());
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut output = fs::File::create(&destination).map_err(|error| error.to_string())?;
        let written = std::io::copy(&mut entry, &mut output).map_err(|error| error.to_string())?;
        output.flush().map_err(|error| error.to_string())?;
        if written > entry.size() {
            return Err(format!(
                "Archive entry {raw_name} exceeded its declared size"
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = entry.unix_mode() {
                let permissions = fs::Permissions::from_mode(mode & 0o777);
                let _ = fs::set_permissions(&destination, permissions);
            }
        }
    }
    Ok(files)
}

fn plist_get<'a>(dict: &'a plist::Dictionary, key: &str) -> Option<&'a Value> {
    dict.get(key)
}

fn as_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_string).map(ToString::to_string)
}

fn as_bool(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_boolean).unwrap_or(default)
}

fn as_integer(value: Option<&Value>) -> Option<i64> {
    value.and_then(|value| {
        if let Some(number) = value.as_unsigned_integer() {
            i64::try_from(number).ok()
        } else if let Some(number) = value.as_signed_integer() {
            Some(number)
        } else {
            value.as_real().map(|number| number as i64)
        }
    })
}

fn plist_scalar_to_string(value: &Value) -> Option<String> {
    if let Some(text) = value.as_string() {
        Some(text.to_string())
    } else if let Some(flag) = value.as_boolean() {
        Some(if flag { "1".into() } else { "0".into() })
    } else if let Some(number) = value.as_unsigned_integer() {
        Some(number.to_string())
    } else if let Some(number) = value.as_signed_integer() {
        Some(number.to_string())
    } else {
        value.as_real().map(|number| number.to_string())
    }
}

struct RawObject {
    uid: String,
    kind: String,
    config: plist::Dictionary,
}

fn raw_objects(root: &plist::Dictionary) -> Vec<RawObject> {
    let Some(objects) = root.get("objects").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for object in objects {
        let Some(dict) = object.as_dictionary() else {
            continue;
        };
        let Some(uid) = as_string(dict.get("uid")) else {
            continue;
        };
        let Some(kind) = as_string(dict.get("type")) else {
            continue;
        };
        let config = dict
            .get("config")
            .and_then(Value::as_dictionary)
            .cloned()
            .unwrap_or_default();
        result.push(RawObject { uid, kind, config });
    }
    result
}

fn raw_connections(root: &plist::Dictionary) -> BTreeMap<String, Vec<String>> {
    let mut result = BTreeMap::new();
    let Some(connections) = root.get("connections").and_then(Value::as_dictionary) else {
        return result;
    };
    for (source, targets) in connections {
        let mut list = Vec::new();
        let Some(array) = targets.as_array() else {
            continue;
        };
        for target in array {
            if let Some(text) = target.as_string() {
                // Very old workflows occasionally store plain UID strings.
                list.push(text.to_string());
                continue;
            }
            let Some(dict) = target.as_dictionary() else {
                continue;
            };
            let modifiers = as_integer(dict.get("modifiers")).unwrap_or(0);
            if modifiers != 0 {
                // Modifier-only alternative links are not independently
                // actionable; ignoring them is safer than firing all variants.
                continue;
            }
            if let Some(destination) = as_string(dict.get("destinationuid")) {
                list.push(destination);
            }
        }
        list.dedup();
        result.insert(source.clone(), list);
    }
    result
}

type Translation = (
    Workflow,
    BTreeMap<String, usize>,
    BTreeMap<String, Vec<String>>,
);

fn translate_plist(root: &plist::Dictionary, workflows_root: &Path) -> Result<Translation, String> {
    let name = as_string(root.get("name")).unwrap_or_else(|| "Imported Workflow".into());
    let bundle_id = as_string(root.get("bundleid"));
    let id = bundle_id
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| slugify(&name));
    let mut workflow = Workflow::new(id.clone(), name);
    workflow.bundle_id = bundle_id;
    workflow.version = as_string(root.get("version")).unwrap_or_else(|| "1.0.0".into());
    workflow.description = as_string(root.get("description")).unwrap_or_default();
    workflow.author = as_string(root.get("createdby")).unwrap_or_default();
    if let Some(variables) = root.get("variables").and_then(Value::as_dictionary) {
        for (key, value) in variables {
            if let Some(text) = plist_scalar_to_string(value) {
                workflow.variables.insert(key.clone(), text);
            }
        }
    }

    let connections = raw_connections(root);
    let objects = raw_objects(root);
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    let mut translated: BTreeMap<String, Object> = BTreeMap::new();
    let mut filter_triggers: Vec<Trigger> = Vec::new();
    let mut keyword_objects: Vec<(String, Trigger)> = Vec::new();

    // The workflow directory does not exist yet. Helper scripts resolve their
    // paths relative to it at runtime; for import-time existence checks we use
    // the eventual target directory.
    let preview_dir = workflows_root.join(slugify(&id));

    for object in &objects {
        let result = match object.kind.as_str() {
            "alfred.workflow.input.scriptfilter" => translate_script_filter(
                &object.config,
                &preview_dir,
                &object.uid,
                &mut workflow.warnings,
            ),
            "alfred.workflow.input.keyword" => {
                match translate_keyword(&object.config, &object.uid, &connections) {
                    KeywordTranslation::Trigger(trigger) => {
                        keyword_objects.push((object.uid.clone(), trigger));
                        continue;
                    }
                    KeywordTranslation::Unsupported(reason) => Err(reason),
                }
            }
            "alfred.workflow.action.script" => {
                translate_run_script(&object.config, &preview_dir, &mut workflow.warnings)
            }
            "alfred.workflow.action.openurl" => translate_open_url(&object.config),
            "alfred.workflow.output.clipboard" => translate_copy(&object.config),
            "alfred.workflow.output.notification" => translate_notify(&object.config),
            "alfred.workflow.action.launchfiles" | "alfred.workflow.action.openfile" => {
                translate_open_path(&object.config)
            }
            _ => Err(format!("Unsupported Alfred object type {}", object.kind)),
        };
        match result {
            Ok((native, trigger)) => {
                translated.insert(object.uid.clone(), native);
                if let Some(trigger) = trigger {
                    filter_triggers.push(trigger);
                }
            }
            Err(reason) => {
                *unsupported.entry(object.kind.clone()).or_insert(0) += 1;
                workflow.warnings.push(format!("{}: {reason}", object.uid));
            }
        }
    }
    // Keyword objects have no native counterpart; they become triggers once
    // their target has been translated.
    for (_uid, mut trigger) in keyword_objects {
        if translated.contains_key(&trigger.target) {
            if trigger.title.trim().is_empty() {
                trigger.title = format!("Run “{}”", trigger.keyword);
            }
            filter_triggers.push(trigger);
        } else {
            workflow.warnings.push(format!(
                "Keyword `{}` points to an unsupported or missing object; trigger skipped",
                trigger.keyword
            ));
        }
    }

    // Keep only connections between translated objects.
    let mut native_connections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (source, targets) in &connections {
        if !translated.contains_key(source) {
            continue;
        }
        let list: Vec<String> = targets
            .iter()
            .filter(|target| translated.contains_key(*target))
            .cloned()
            .collect();
        if !list.is_empty() {
            native_connections.insert(source.clone(), list);
        }
    }
    workflow.objects = translated;
    workflow.connections = native_connections;
    workflow.triggers = dedupe_triggers(filter_triggers);
    let has_user_config = root
        .get("userconfigurationconfig")
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty());
    if has_user_config {
        workflow.warnings.push(
            "User Configuration forms are not imported; edit workflow.json variables instead"
                .into(),
        );
    }
    Ok((workflow, unsupported, connections))
}

fn dedupe_triggers(triggers: Vec<Trigger>) -> Vec<Trigger> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for trigger in triggers {
        if seen.insert((trigger.keyword.to_lowercase(), trigger.target.clone())) {
            result.push(trigger);
        }
    }
    result
}

enum KeywordTranslation {
    Trigger(Trigger),
    Unsupported(String),
}

fn translate_keyword(
    config: &plist::Dictionary,
    uid: &str,
    connections: &BTreeMap<String, Vec<String>>,
) -> KeywordTranslation {
    let keyword = as_string(plist_get(config, "keyword")).unwrap_or_default();
    if keyword.trim().is_empty() {
        return KeywordTranslation::Unsupported("Keyword input has no keyword".into());
    }
    // The source keyword object's own UID identifies it in the graph; its first
    // target is the action or input it runs.
    let Some(target) = connections
        .get(uid)
        .and_then(|targets| targets.first())
        .cloned()
    else {
        return KeywordTranslation::Unsupported(format!(
            "Keyword `{keyword}` has no connected object"
        ));
    };
    let title = as_string(plist_get(config, "text"))
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| format!("Run “{keyword}”"));
    let subtitle = as_string(plist_get(config, "subtext")).unwrap_or_default();
    let with_space = as_bool(plist_get(config, "withspace"), true);
    let _argument_type = as_integer(plist_get(config, "argumenttype")).unwrap_or(1);
    KeywordTranslation::Trigger(Trigger {
        keyword,
        title,
        subtitle,
        target,
        with_space,
    })
}

fn translate_script_filter(
    config: &plist::Dictionary,
    dir: &Path,
    uid: &str,
    warnings: &mut Vec<String>,
) -> Result<(Object, Option<Trigger>), String> {
    let keyword = as_string(plist_get(config, "keyword")).unwrap_or_default();
    let (command, input, escaping, script_warnings) = build_script_command(config, dir, true)?;
    warnings.extend(
        script_warnings
            .into_iter()
            .map(|warning| format!("{uid}: {warning}")),
    );
    let argument = match as_integer(plist_get(config, "argumenttype")).unwrap_or(1) {
        0 => ArgumentMode::Required,
        2 => ArgumentMode::NoArgument,
        _ => ArgumentMode::Optional,
    };
    let with_space = as_bool(plist_get(config, "withspace"), true);
    let queue_delay_mode = as_integer(plist_get(config, "queuedelaymode")).unwrap_or(0);
    let queue_delay_custom = as_integer(plist_get(config, "queuedelaycustom"))
        .unwrap_or(0)
        .clamp(1, 10);
    let queue_delay_ms = if queue_delay_mode == 0 {
        0
    } else {
        queue_delay_custom as u64 * 100
    };
    let filter_results = as_bool(plist_get(config, "alfredfiltersresults"), false);
    let title = as_string(plist_get(config, "title")).unwrap_or_else(|| "Search workflow".into());
    let subtitle = as_string(plist_get(config, "subtext")).unwrap_or_default();
    let running_subtitle = as_string(plist_get(config, "runningsubtext"));
    let script_filter = ScriptFilter {
        command,
        input,
        escaping,
        argument,
        filter_results,
        queue_delay_ms,
        timeout_ms: 5_000,
        placeholder_title: if title.trim().is_empty() {
            None
        } else {
            Some(title.clone())
        },
        placeholder_subtitle: running_subtitle.or_else(|| Some(subtitle.clone())),
        environment: BTreeMap::new(),
    };
    let object = Object::ScriptFilter(script_filter);
    let trigger = if keyword.trim().is_empty() {
        None
    } else {
        Some(Trigger {
            keyword,
            title,
            subtitle,
            target: uid.to_string(),
            with_space,
        })
    };
    Ok((object, trigger))
}

fn translate_run_script(
    config: &plist::Dictionary,
    dir: &Path,
    warnings: &mut Vec<String>,
) -> Result<(Object, Option<Trigger>), String> {
    let (command, input, escaping, script_warnings) = build_script_command(config, dir, false)?;
    warnings.extend(
        script_warnings
            .into_iter()
            .map(|warning| format!("script action: {warning}")),
    );
    Ok((
        Object::RunScript(RunScript {
            command,
            input,
            escaping,
            timeout_ms: 5_000,
        }),
        None,
    ))
}

fn translate_open_url(config: &plist::Dictionary) -> Result<(Object, Option<Trigger>), String> {
    let url = as_string(plist_get(config, "url"))
        .ok_or_else(|| "Open URL object has no URL".to_string())?;
    let trimmed = url.trim();
    let encode =
        trimmed != "{query}" && (trimmed.starts_with("http://") || trimmed.starts_with("https://"));
    Ok((Object::OpenUrl(OpenUrl { url, encode }), None))
}

fn translate_copy(config: &plist::Dictionary) -> Result<(Object, Option<Trigger>), String> {
    let text = as_string(plist_get(config, "text"))
        .or_else(|| as_string(plist_get(config, "arg")))
        .unwrap_or_else(|| "{query}".into());
    Ok((Object::Copy(CopyText { text }), None))
}

fn translate_notify(config: &plist::Dictionary) -> Result<(Object, Option<Trigger>), String> {
    Ok((
        Object::Notify(Notify {
            title: as_string(plist_get(config, "title")).unwrap_or_default(),
            text: as_string(plist_get(config, "text")).unwrap_or_else(|| "{query}".into()),
        }),
        None,
    ))
}

fn translate_open_path(config: &plist::Dictionary) -> Result<(Object, Option<Trigger>), String> {
    let path = as_string(plist_get(config, "path"))
        .or_else(|| as_string(plist_get(config, "file")))
        .unwrap_or_else(|| "{query}".into());
    Ok((Object::OpenPath(OpenPath { path }), None))
}

/// Build a command from an Alfred script configuration. Returns
/// `(command, input mode, escaping mask, warnings)`.
fn build_script_command(
    config: &plist::Dictionary,
    dir: &Path,
    _is_filter: bool,
) -> Result<(CommandSpec, InputMode, u8, Vec<String>), String> {
    let script = as_string(plist_get(config, "script")).unwrap_or_default();
    let scriptfile = as_string(plist_get(config, "scriptfile")).unwrap_or_default();
    let language_type = as_integer(plist_get(config, "type")).unwrap_or(0);
    let script_arg_type = as_integer(plist_get(config, "scriptargtype")).unwrap_or(0);
    let escaping = as_integer(plist_get(config, "escaping"))
        .unwrap_or(0)
        .clamp(0, 127) as u8;
    let mut warnings = Vec::new();

    if !script.trim().is_empty() {
        let Some(shell) = shell_for_language(language_type, &mut warnings) else {
            return Err(format!(
                "Script language type {language_type} is not supported (only bash/zsh and external scripts are translated)"
            ));
        };
        let command = CommandSpec::Argv(vec!["-c".into(), script]);
        // Insert the shell program before "-c".
        let mut argv = vec![shell];
        if let CommandSpec::Argv(args) = command {
            argv.extend(args);
        }
        // "$0" for the script is a fixed placeholder; in argv mode the query is
        // appended after it and arrives as "$1".
        argv.push("kestrel".into());
        let input = if script_arg_type == 1 {
            InputMode::Argv
        } else {
            InputMode::Placeholder
        };
        let escaping = if input == InputMode::Placeholder {
            escaping
        } else {
            0
        };
        Ok((CommandSpec::Argv(argv), input, escaping, warnings))
    } else if !scriptfile.trim().is_empty() {
        let resolved = resolve_workflow_path(&scriptfile, dir);
        if !resolved.is_file() {
            return Err(format!(
                "External script `{}` does not exist",
                resolved.display()
            ));
        }
        let (program, mut args) = external_command_for(&resolved);
        args.push(resolved.to_string_lossy().into_owned());
        if !open::command_exists(&program) {
            warnings.push(format!(
                "Interpreter `{program}` for external script was not found on PATH"
            ));
        }
        warnings.push(
            "External scripts receive the query as argv; `{query}` substitution is not applied to file contents"
                .into(),
        );
        Ok((
            CommandSpec::Argv({
                let mut argv = vec![program];
                argv.extend(args);
                argv
            }),
            InputMode::Argv,
            0,
            warnings,
        ))
    } else {
        Err("Script object has neither inline script nor script file".into())
    }
}

fn shell_for_language(language_type: i64, warnings: &mut Vec<String>) -> Option<String> {
    match language_type {
        0 => {
            if open::command_exists("bash") {
                Some("bash".into())
            } else if open::command_exists("sh") {
                warnings.push("bash was not found; running the script with sh".into());
                Some("sh".into())
            } else {
                warnings.push(
                    "No POSIX shell was found; the imported script cannot run on this machine"
                        .into(),
                );
                Some("sh".into())
            }
        }
        5 => {
            if open::command_exists("zsh") {
                Some("zsh".into())
            } else if open::command_exists("sh") {
                warnings.push("zsh was not found; running the script with sh".into());
                Some("sh".into())
            } else {
                warnings.push(
                    "No POSIX shell was found; the imported script cannot run on this machine"
                        .into(),
                );
                Some("sh".into())
            }
        }
        _ => None,
    }
}

fn resolve_workflow_path(value: &str, dir: &Path) -> PathBuf {
    let expanded = expand_tilde(value);
    if expanded.is_absolute() {
        expanded
    } else {
        dir.join(expanded)
    }
}

fn external_command_for(path: &Path) -> (String, Vec<String>) {
    if let Ok(file) = fs::File::open(path) {
        let mut reader = std::io::BufReader::new(file);
        let mut first_line = String::new();
        if std::io::BufRead::read_line(&mut reader, &mut first_line).is_ok() {
            if let Some(rest) = first_line.trim_end().strip_prefix("#!") {
                let tokens: Vec<&str> = rest.split_whitespace().collect();
                if let Some(first) = tokens.first() {
                    if first.ends_with("/env") {
                        if let Some(program) = tokens.get(1) {
                            return ((*program).to_string(), Vec::new());
                        }
                    } else if !first.is_empty() {
                        let args: Vec<String> =
                            tokens.iter().skip(1).map(|s| (*s).to_string()).collect();
                        // Extra args from a shebang precede the script path.
                        return ((*first).to_string(), args);
                    }
                }
            }
        }
    }
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
    {
        Some(ext) if ext == "py" => ("python3".into(), Vec::new()),
        Some(ext) if ext == "js" || ext == "mjs" || ext == "cjs" => ("node".into(), Vec::new()),
        Some(ext) if ext == "sh" || ext == "bash" => ("bash".into(), Vec::new()),
        Some(ext) if ext == "zsh" => ("zsh".into(), Vec::new()),
        Some(ext) if ext == "rb" => ("ruby".into(), Vec::new()),
        Some(ext) if ext == "pl" => ("perl".into(), Vec::new()),
        Some(ext) if ext == "php" => ("php".into(), Vec::new()),
        _ => (path.to_string_lossy().into_owned(), Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "kestrel-import-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn sample_plist(script: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>bundleid</key><string>com.example.sample</string>
<key>name</key><string>Sample Flow</string>
<key>version</key><string>1.2.3</string>
<key>description</key><string>A test workflow</string>
<key>createdby</key><string>Kestrel Tests</string>
<key>variables</key><dict><key>greeting</key><string>hello</string></dict>
<key>objects</key><array>
  <dict><key>uid</key><string>FILTER</string><key>type</key><string>alfred.workflow.input.scriptfilter</string>
    <key>config</key><dict>
      <key>keyword</key><string>samp</string><key>title</key><string>Sample search</string>
      <key>subtext</key><string>Search the sample</string><key>withspace</key><true/>
      <key>argumenttype</key><integer>1</integer><key>script</key><string>{script}</string>
      <key>type</key><integer>0</integer><key>scriptargtype</key><integer>1</integer>
      <key>escaping</key><integer>0</integer><key>alfredfiltersresults</key><false/>
      <key>queuedelaymode</key><integer>0</integer>
    </dict>
  </dict>
  <dict><key>uid</key><string>KEY</string><key>type</key><string>alfred.workflow.input.keyword</string>
    <key>config</key><dict><key>keyword</key><string>run-sample</string><key>text</key><string>Run sample</string>
    <key>subtext</key><string>via keyword</string><key>withspace</key><true/></dict>
  </dict>
  <dict><key>uid</key><string>SCRIPT</string><key>type</key><string>alfred.workflow.action.script</string>
    <key>config</key><dict><key>script</key><string>printf '%s' "$1"</string><key>type</key><integer>0</integer>
    <key>scriptargtype</key><integer>1</integer><key>escaping</key><integer>0</integer></dict>
  </dict>
  <dict><key>uid</key><string>COPY</string><key>type</key><string>alfred.workflow.output.clipboard</string>
    <key>config</key><dict><key>text</key><string>{{query}}</string></dict>
  </dict>
  <dict><key>uid</key><string>AS</string><key>type</key><string>alfred.workflow.action.applescript</string>
    <key>config</key><dict><key>applescript</key><string>display dialog "hi"</string></dict>
  </dict>
</array>
<key>connections</key><dict>
  <key>FILTER</key><array><dict><key>destinationuid</key><string>SCRIPT</string><key>modifiers</key><integer>0</integer></dict></array>
  <key>KEY</key><array><dict><key>destinationuid</key><string>SCRIPT</string><key>modifiers</key><integer>0</integer></dict></array>
  <key>SCRIPT</key><array><dict><key>destinationuid</key><string>COPY</string><key>modifiers</key><integer>0</integer></dict></array>
</dict>
<key>disabled</key><false/>
</dict></plist>"#
        )
    }

    fn make_archive(plist: &str) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("info.plist", options).unwrap();
        writer.write_all(plist.as_bytes()).unwrap();
        writer.start_file("README.txt", options).unwrap();
        writer.write_all(b"sample readme").unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn imports_native_equivalent_graph() {
        let root = temp_root("graph");
        let archive = make_archive(&sample_plist("printf '{\"items\":[]}'"));
        let report = import_alfred_bytes(&archive, "Sample.alfredworkflow", &root).unwrap();
        let workflow = report.workflow;
        assert_eq!(workflow.id, "com.example.sample");
        assert_eq!(workflow.name, "Sample Flow");
        assert_eq!(workflow.version, "1.2.3");
        assert!(workflow.objects.contains_key("FILTER"));
        assert!(workflow.objects.contains_key("SCRIPT"));
        assert!(workflow.objects.contains_key("COPY"));
        assert!(!workflow.objects.contains_key("AS"));
        assert_eq!(workflow.triggers.len(), 2);
        let trigger = workflow
            .triggers
            .iter()
            .find(|t| t.keyword == "samp")
            .unwrap();
        assert_eq!(trigger.target, "FILTER");
        assert_eq!(workflow.connections["SCRIPT"], vec!["COPY"]);
        assert!(report
            .unsupported
            .iter()
            .any(|kind| kind.contains("applescript")));
        assert!(report.directory.join("workflow.json").is_file());
        assert_eq!(
            fs::read_to_string(report.directory.join("README.txt")).unwrap(),
            "sample readme"
        );
        // Importing again replaces the same directory.
        let report_again = import_alfred_bytes(&archive, "Sample.alfredworkflow", &root).unwrap();
        assert_eq!(report_again.directory, report.directory);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unsafe_paths_are_rejected() {
        let root = temp_root("unsafe");
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        writer.start_file("info.plist", options).unwrap();
        writer
            .write_all(sample_plist("printf '{}'").as_bytes())
            .unwrap();
        writer.start_file("../escape.txt", options).unwrap();
        writer.write_all(b"bad").unwrap();
        let archive = writer.finish().unwrap().into_inner();
        let error = import_alfred_bytes(&archive, "Bad.alfredworkflow", &root).unwrap_err();
        assert!(error.contains("unsafe path"), "{error}");
        assert!(!root.parent().unwrap().join("escape.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
