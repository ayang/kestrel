//! Workflow execution: script filters, action chains and process supervision.
//!
//! Scripts run in a worker thread with captured stdout/stderr and a hard
//! timeout. Nothing in this module touches the UI directly; actions are
//! returned as [`Effect`] values so the caller can apply them safely.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::model::{WorkflowResultItem, WorkflowScriptOutput};
use crate::platform::paths;
use crate::util::{strip_bom, truncate_chars};

use super::model::{
    escape_query, CommandSpec, CopyText, InputMode, Notify, Object, OpenPath, OpenUrl, Workflow,
};

const STDOUT_LIMIT: usize = 1_048_576;
const STDERR_LIMIT: usize = 262_144;
const MAX_CHAIN_DEPTH: usize = 32;

#[derive(Clone, Debug)]
pub struct FilterOutcome {
    pub items: Vec<WorkflowResultItem>,
    pub variables: BTreeMap<String, String>,
    pub error: Option<String>,
    pub logs: Vec<String>,
    pub duration_ms: u64,
}

impl FilterOutcome {
    fn failed(error: String, duration_ms: u64, logs: Vec<String>) -> Self {
        Self {
            items: Vec::new(),
            variables: BTreeMap::new(),
            error: Some(error),
            logs,
            duration_ms,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    OpenUrl(String),
    OpenPath(String),
    Copy(String),
    Notify { title: String, text: String },
}

#[derive(Clone, Debug, Default)]
pub struct ChainOutcome {
    pub effects: Vec<Effect>,
    pub errors: Vec<String>,
    pub logs: Vec<String>,
}

/// Execute a Script Filter object and parse its Alfred-compatible JSON output.
pub fn run_script_filter(
    workflow: &Workflow,
    object_id: &str,
    query: &str,
    session_variables: &BTreeMap<String, String>,
) -> FilterOutcome {
    let started = Instant::now();
    let mut logs = Vec::new();
    let object = workflow.object(object_id);
    let Some(Object::ScriptFilter(filter)) = object else {
        return FilterOutcome::failed(
            format!(
                "Workflow `{}` has no script filter `{object_id}`",
                workflow.name
            ),
            elapsed_ms(started),
            logs,
        );
    };
    let mut variables = workflow.variables.clone();
    variables.extend(session_variables.clone());
    variables.extend(filter.environment.clone());
    let incoming = vec![query.to_string()];
    let output = match invoke_script(
        workflow,
        &filter.command,
        &filter.input,
        filter.escaping,
        &incoming,
        &variables,
        filter_keyword(workflow, object_id),
        Some(query),
        filter.timeout_ms.max(100),
        &filter.environment,
    ) {
        Ok(output) => output,
        Err(error) => {
            logs.push(error.clone());
            return FilterOutcome::failed(error, elapsed_ms(started), logs);
        }
    };
    logs.push(format!(
        "script filter `{object_id}` finished in {} ms (exit {}, timeout {})",
        elapsed_ms(started),
        if output.success { "ok" } else { "error" },
        output.timed_out
    ));
    if !output.stderr.trim().is_empty() {
        logs.push(format!(
            "stderr: {}",
            truncate_chars(output.stderr.trim(), 400)
        ));
    }
    if output.timed_out {
        return FilterOutcome::failed(
            format!(
                "Script filter timed out after {} ms",
                filter.timeout_ms.max(100)
            ),
            elapsed_ms(started),
            logs,
        );
    }
    let stdout = output.stdout.trim();
    if stdout.is_empty() {
        return FilterOutcome::failed(
            if output.stderr.trim().is_empty() {
                "Script filter produced no output".to_string()
            } else {
                format!(
                    "Script filter produced no output. stderr: {}",
                    truncate_chars(output.stderr.trim(), 400)
                )
            },
            elapsed_ms(started),
            logs,
        );
    }
    let json_text = strip_bom(stdout);
    let parsed: Result<WorkflowScriptOutput, serde_json::Error> =
        match serde_json::from_str(json_text) {
            Ok(output) => Ok(output),
            Err(first_error) => {
                // Be forgiving about a leading log line by trying the outermost
                // JSON object. This is a convenience, not a general parser.
                match (json_text.find('{'), json_text.rfind('}')) {
                    (Some(start), Some(end)) if end > start => {
                        serde_json::from_str(&json_text[start..=end]).map_err(|_| first_error)
                    }
                    _ => Err(first_error),
                }
            }
        };
    match parsed {
        Ok(output) => FilterOutcome {
            items: output.items,
            variables: output.variables,
            error: None,
            logs,
            duration_ms: elapsed_ms(started),
        },
        Err(error) => {
            logs.push(format!("stdout: {}", truncate_chars(stdout, 300)));
            FilterOutcome::failed(
                format!(
                    "Invalid Script Filter JSON: {error}. Output began: {}",
                    truncate_chars(stdout, 180)
                ),
                elapsed_ms(started),
                logs,
            )
        }
    }
}

/// Find the keyword that led to a script-filter object, for compatibility env vars.
fn filter_keyword<'a>(workflow: &'a Workflow, object_id: &str) -> Option<&'a str> {
    workflow
        .triggers
        .iter()
        .find(|trigger| trigger.target == object_id)
        .map(|trigger| trigger.keyword.as_str())
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

struct ProcessOutput {
    stdout: String,
    stderr: String,
    success: bool,
    timed_out: bool,
}

#[allow(clippy::too_many_arguments)]
fn invoke_script(
    workflow: &Workflow,
    command_spec: &CommandSpec,
    input_mode: &InputMode,
    escaping: u8,
    incoming: &[String],
    variables: &BTreeMap<String, String>,
    keyword: Option<&str>,
    query: Option<&str>,
    timeout_ms: u64,
    extra_env: &BTreeMap<String, String>,
) -> Result<ProcessOutput, String> {
    let (program, mut args) = command_spec.program_and_args();
    if program.trim().is_empty() {
        return Err("Workflow command has no program".into());
    }
    for value in variables.values() {
        if value.len() > 64_000 {
            return Err("Workflow variable is unreasonably large".into());
        }
    }
    let arg_text = incoming.join(" ");
    let mut program = program;
    match input_mode {
        InputMode::Argv => {
            for arg in &mut args {
                *arg = Workflow::substitute(arg, "", variables, false);
            }
            program = Workflow::substitute(&program, "", variables, false);
            args.extend(incoming.iter().cloned());
        }
        InputMode::Placeholder => {
            let escaped = escape_query(&arg_text, escaping);
            program = Workflow::substitute(&program, &escaped, variables, false);
            for arg in &mut args {
                *arg = Workflow::substitute(arg, &escaped, variables, false);
            }
        }
    }
    let cwd = command_spec
        .cwd()
        .map(|cwd| {
            let path = Path::new(cwd);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                workflow.dir.join(path)
            }
        })
        .unwrap_or_else(|| workflow.dir.clone());
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    for (key, value) in extra_env {
        env.insert(key.clone(), value.clone());
    }
    for (key, value) in command_spec.env() {
        env.insert(key.clone(), value.clone());
    }
    run_process(
        &program,
        &args,
        &cwd,
        &env,
        workflow,
        variables,
        keyword,
        query,
        Duration::from_millis(timeout_ms.max(100)),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_process(
    program: &str,
    args: &[String],
    cwd: &Path,
    extra_env: &BTreeMap<String, String>,
    workflow: &Workflow,
    variables: &BTreeMap<String, String>,
    keyword: Option<&str>,
    query: Option<&str>,
    timeout: Duration,
) -> Result<ProcessOutput, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if cwd.is_dir() {
        command.current_dir(cwd);
    } else {
        return Err(format!(
            "Workflow working directory does not exist: {}",
            cwd.display()
        ));
    }
    apply_environment(&mut command, workflow, variables, keyword, query);
    for (key, value) in extra_env {
        if valid_env_key(key) {
            command.env(key, value);
        }
    }
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!("Program `{program}` was not found (is it installed and on PATH?)")
        } else {
            format!("Could not start `{program}`: {error}")
        }
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_handle = thread::spawn(move || read_limited(stdout, STDOUT_LIMIT));
    let stderr_handle = thread::spawn(move || read_limited(stderr, STDERR_LIMIT));

    let started = Instant::now();
    let mut timed_out = false;
    let mut success = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                success = status.success();
                break;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not wait for `{program}`: {error}"));
            }
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let (stdout_bytes, _) = stdout_handle.join().unwrap_or_default();
    let (stderr_bytes, _) = stderr_handle.join().unwrap_or_default();
    Ok(ProcessOutput {
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        success,
        timed_out,
    })
}

fn read_limited<R: Read>(reader: Option<R>, limit: usize) -> (Vec<u8>, bool) {
    let Some(mut reader) = reader else {
        return (Vec::new(), false);
    };
    let mut output = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if output.len() < limit {
                    let remaining = limit - output.len();
                    let take = remaining.min(count);
                    output.extend_from_slice(&buffer[..take]);
                    if take < count {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (output, truncated)
}

fn valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') && !key.contains('=')
}

fn apply_environment(
    command: &mut Command,
    workflow: &Workflow,
    variables: &BTreeMap<String, String>,
    keyword: Option<&str>,
    query: Option<&str>,
) {
    // Expose workflow variables as environment variables (Alfred convention).
    for (key, value) in variables {
        if valid_env_key(key) {
            command.env(key, value);
        }
    }
    let data_dir = paths::workflow_data_dir(&crate::util::slugify(&workflow.id));
    let cache_dir = paths::workflow_cache_dir(&crate::util::slugify(&workflow.id));
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::create_dir_all(&cache_dir);
    let bundle_id = workflow
        .bundle_id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| workflow.id.clone());
    command
        .env("kestrel_version", env!("CARGO_PKG_VERSION"))
        .env("kestrel_workflow_id", &workflow.id)
        .env("kestrel_workflow_dir", &workflow.dir)
        .env("alfred_workflow_bundleid", &bundle_id)
        .env("alfred_workflow_name", &workflow.name)
        .env("alfred_workflow_description", &workflow.description)
        .env("alfred_workflow_version", &workflow.version)
        .env("alfred_workflow_uid", &workflow.id)
        .env("alfred_workflow_data", &data_dir)
        .env("alfred_workflow_cache", &cache_dir)
        // Compatibility ABI marker used by existing Alfred workflows. Kestrel
        // reports its own version separately through `kestrel_version`.
        .env("alfred_version", "6.0.6")
        .env("alfred_version_build", "3247")
        .env("alfred_preferences", paths::config_dir())
        .env("alfred_preferences_localhash", "kestrel")
        .env("alfred_theme", "theme.kestrel.default")
        .env("alfred_theme_background", "rgba(18,20,26,0.97)")
        .env("alfred_theme_selection_background", "rgba(246,180,90,0.22)")
        .env("alfred_theme_subtext", "0");
    if let Some(keyword) = keyword {
        command.env("alfred_workflow_keyword", keyword);
    }
    if let Some(query) = query {
        command.env("KESTREL_QUERY", query);
        command.env("KESTREL_WORKFLOW_QUERY", query);
    }
    if std::env::var("KESTREL_DEBUG").is_ok_and(|value| value == "1") {
        command.env("alfred_debug", "1");
    }
    // Make common user tool locations visible to scripts even when Kestrel was
    // started from a desktop session with a minimal PATH.
    let mut path_entries: Vec<String> = Vec::new();
    if let Some(existing) = std::env::var_os("PATH") {
        path_entries
            .extend(std::env::split_paths(&existing).map(|p| p.to_string_lossy().into_owned()));
    }
    let home = paths::home_dir();
    let extras: Vec<PathBuf> = if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]
    } else {
        vec![home.join(".local/bin"), home.join(".cargo/bin")]
    };
    for extra in extras.into_iter().rev() {
        if extra.is_dir() {
            let text = extra.to_string_lossy().into_owned();
            if !path_entries.contains(&text) {
                path_entries.insert(0, text);
            }
        }
    }
    if !path_entries.is_empty() {
        command.env(
            "PATH",
            std::env::join_paths(path_entries).unwrap_or_default(),
        );
    }
}

/// Execute an action chain starting at `start`. The supplied arguments are
/// passed to the first run-script object and then transformed by stdout.
pub fn run_action_chain(
    workflow: &Workflow,
    start: &str,
    args: &[String],
    session_variables: &BTreeMap<String, String>,
) -> ChainOutcome {
    let mut variables = workflow.variables.clone();
    variables.extend(session_variables.clone());
    let mut outcome = ChainOutcome::default();
    let mut active = Vec::new();
    run_node(
        workflow,
        start,
        args.to_vec(),
        &variables,
        &mut outcome,
        &mut active,
        0,
    );
    outcome
}

fn run_node(
    workflow: &Workflow,
    id: &str,
    args: Vec<String>,
    variables: &BTreeMap<String, String>,
    outcome: &mut ChainOutcome,
    active: &mut Vec<String>,
    depth: usize,
) {
    if depth >= MAX_CHAIN_DEPTH {
        outcome
            .errors
            .push(format!("Workflow chain exceeded {MAX_CHAIN_DEPTH} steps"));
        return;
    }
    if active.iter().any(|entry| entry == id) {
        outcome
            .errors
            .push(format!("Workflow chain contains a cycle at `{id}`"));
        return;
    }
    let Some(object) = workflow.object(id) else {
        outcome
            .errors
            .push(format!("Workflow object `{id}` does not exist"));
        return;
    };
    active.push(id.to_string());
    let arg_text = args.join(" ");
    let mut next_args = args.clone();
    let mut should_continue = true;
    match object {
        Object::RunScript(script) => {
            let started = Instant::now();
            match invoke_script(
                workflow,
                &script.command,
                &script.input,
                script.escaping,
                &args,
                variables,
                None,
                None,
                script.timeout_ms.max(100),
                &BTreeMap::new(),
            ) {
                Ok(output) => {
                    outcome.logs.push(format!(
                        "script `{id}` finished in {} ms (exit {})",
                        elapsed_ms(started),
                        if output.success { "ok" } else { "error" }
                    ));
                    if !output.stderr.trim().is_empty() {
                        outcome.logs.push(format!(
                            "stderr: {}",
                            truncate_chars(output.stderr.trim(), 400)
                        ));
                    }
                    if output.timed_out {
                        outcome.errors.push(format!(
                            "Script `{id}` timed out after {} ms",
                            script.timeout_ms.max(100)
                        ));
                        should_continue = false;
                    } else if !output.success {
                        outcome.errors.push(format!(
                            "Script `{id}` failed{}{}",
                            if output.stderr.trim().is_empty() {
                                ""
                            } else {
                                ": "
                            },
                            truncate_chars(output.stderr.trim(), 400)
                        ));
                        should_continue = false;
                    } else if !output.stdout.trim_end().is_empty() {
                        next_args = vec![output.stdout.trim_end().to_string()];
                    }
                }
                Err(error) => {
                    outcome
                        .errors
                        .push(format!("Script `{id}` failed: {error}"));
                    should_continue = false;
                }
            }
        }
        Object::ScriptFilter(_) => {
            outcome.errors.push(format!(
                "Object `{id}` is a Script Filter and cannot be actioned directly"
            ));
            should_continue = false;
        }
        Object::OpenUrl(OpenUrl { url, encode }) => {
            let target = Workflow::substitute(url, &arg_text, variables, *encode);
            if target.trim().is_empty() {
                outcome
                    .errors
                    .push(format!("Open URL `{id}` produced an empty URL"));
                should_continue = false;
            } else {
                outcome
                    .effects
                    .push(Effect::OpenUrl(target.trim().to_string()));
            }
        }
        Object::OpenPath(OpenPath { path }) => {
            let target = if path.trim().is_empty() {
                arg_text.clone()
            } else {
                Workflow::substitute(path, &arg_text, variables, false)
            };
            if target.trim().is_empty() {
                outcome
                    .errors
                    .push(format!("Open Path `{id}` produced an empty path"));
                should_continue = false;
            } else {
                outcome
                    .effects
                    .push(Effect::OpenPath(target.trim().to_string()));
            }
        }
        Object::Copy(CopyText { text }) => {
            let value = if text.is_empty() {
                arg_text.clone()
            } else {
                Workflow::substitute(text, &arg_text, variables, false)
            };
            if value.is_empty() {
                outcome
                    .errors
                    .push(format!("Clipboard object `{id}` produced empty text"));
                should_continue = false;
            } else {
                outcome.effects.push(Effect::Copy(value));
            }
        }
        Object::Notify(Notify { title, text }) => {
            let title = if title.trim().is_empty() {
                workflow.name.clone()
            } else {
                Workflow::substitute(title, &arg_text, variables, false)
            };
            let text = if text.trim().is_empty() {
                arg_text.clone()
            } else {
                Workflow::substitute(text, &arg_text, variables, false)
            };
            outcome.effects.push(Effect::Notify { title, text });
        }
    }
    if should_continue {
        for next in workflow.next_objects(id) {
            run_node(
                workflow,
                next,
                next_args.clone(),
                variables,
                outcome,
                active,
                depth + 1,
            );
        }
    }
    active.pop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::model::{ArgumentMode, RunScript, ScriptFilter, Trigger};
    use std::collections::BTreeMap;

    #[cfg(unix)]
    fn shell(script: &str, _timeout_ms: u64) -> CommandSpec {
        CommandSpec::Argv(vec![
            "sh".into(),
            "-c".into(),
            script.into(),
            "kestrel".into(),
        ])
    }

    #[cfg(unix)]
    fn demo_workflow(script: &str) -> Workflow {
        demo_workflow_with_timeout(script, 5_000)
    }

    #[cfg(unix)]
    fn demo_workflow_with_timeout(script: &str, timeout_ms: u64) -> Workflow {
        let mut workflow = Workflow::new("demo", "Demo Workflow");
        workflow.dir = std::env::temp_dir();
        workflow.objects.insert(
            "filter".into(),
            Object::ScriptFilter(ScriptFilter {
                command: shell(script, timeout_ms),
                input: InputMode::Argv,
                escaping: 0,
                argument: ArgumentMode::Optional,
                filter_results: false,
                queue_delay_ms: 0,
                timeout_ms,
                placeholder_title: None,
                placeholder_subtitle: None,
                environment: BTreeMap::new(),
            }),
        );
        workflow.triggers.push(Trigger {
            keyword: "demo".into(),
            title: "Demo".into(),
            subtitle: String::new(),
            target: "filter".into(),
            with_space: true,
        });
        workflow
    }

    #[cfg(unix)]
    #[test]
    fn script_filter_parses_alfred_json() {
        let workflow = demo_workflow(
            r#"printf '{"items":[{"title":"Hello %s","subtitle":"world","arg":"value with spaces","valid":true},{"title":"Second","arg":["a","b"]}],"variables":{"session":"yes"}}' "$1""#,
        );
        let outcome = run_script_filter(&workflow, "filter", "there", &BTreeMap::new());
        assert!(outcome.error.is_none(), "{:?}", outcome.error);
        assert_eq!(outcome.items.len(), 2);
        assert_eq!(outcome.items[0].title_text(), "Hello there");
        assert_eq!(outcome.items[0].args(), vec!["value with spaces"]);
        assert_eq!(outcome.items[1].args(), vec!["a", "b"]);
        assert_eq!(
            outcome.variables.get("session").map(String::as_str),
            Some("yes")
        );
    }

    #[cfg(unix)]
    #[test]
    fn invalid_json_is_reported() {
        let workflow = demo_workflow("printf 'not json'");
        let outcome = run_script_filter(&workflow, "filter", "", &BTreeMap::new());
        assert!(outcome.error.is_some());
        assert!(outcome.items.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn timeout_is_enforced() {
        let workflow = demo_workflow_with_timeout("sleep 2", 100);
        let outcome = run_script_filter(&workflow, "filter", "", &BTreeMap::new());
        assert!(outcome.error.unwrap_or_default().contains("timed out"));
    }

    #[cfg(unix)]
    #[test]
    fn chain_transforms_argument_and_reports_effects() {
        let mut workflow = demo_workflow("printf '{}'");
        workflow.dir = std::env::temp_dir();
        workflow.objects.insert(
            "upper".into(),
            Object::RunScript(RunScript {
                command: CommandSpec::Argv(vec![
                    "sh".into(),
                    "-c".into(),
                    "printf 'result:%s' \"$1\"".into(),
                    "kestrel".into(),
                ]),
                input: InputMode::Argv,
                escaping: 0,
                timeout_ms: 5_000,
            }),
        );
        workflow.objects.insert(
            "copy".into(),
            Object::Copy(CopyText {
                text: "{query}".into(),
            }),
        );
        workflow.objects.insert(
            "open".into(),
            Object::OpenUrl(OpenUrl {
                url: "https://example.com/?q={query}".into(),
                encode: true,
            }),
        );
        workflow
            .connections
            .insert("upper".into(), vec!["copy".into(), "open".into()]);
        let chain = run_action_chain(
            &workflow,
            "upper",
            &["hello world".into()],
            &BTreeMap::new(),
        );
        assert!(chain.errors.is_empty(), "{:?}", chain.errors);
        assert!(chain
            .effects
            .contains(&Effect::Copy("result:hello world".into())));
        assert!(chain.effects.contains(&Effect::OpenUrl(
            "https://example.com/?q=result%3Ahello%20world".into()
        )));
    }

    #[test]
    fn placeholder_escaping_and_cycle_detection() {
        let mut workflow = Workflow::new("demo", "Demo");
        workflow.dir = std::env::temp_dir();
        workflow.objects.insert(
            "copy".into(),
            Object::Copy(CopyText {
                text: "{query}".into(),
            }),
        );
        workflow
            .connections
            .insert("copy".into(), vec!["copy".into()]);
        let chain = run_action_chain(&workflow, "copy", &["x".into()], &BTreeMap::new());
        assert_eq!(chain.effects, vec![Effect::Copy("x".into())]);
        assert!(chain.errors.iter().any(|error| error.contains("cycle")));
    }
}
