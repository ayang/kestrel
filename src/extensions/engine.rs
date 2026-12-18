use std::path::{Path, PathBuf};

use crate::extensions::model::{ActionSpec, Command, Extension, InputMode};
use crate::extensions::script;
use crate::model::{Action, LaunchSpec};
use crate::platform::apps::AppEntry;
use crate::util::expand_tilde;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchTarget {
    Launch {
        program: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
    },
    OpenPath(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Copy(String),
    OpenUrl(String),
    OpenPath(PathBuf),
    LaunchApp {
        app: Option<String>,
        program: Option<String>,
        args: Vec<String>,
        cwd: Option<PathBuf>,
    },
    Notify {
        title: String,
        text: String,
    },
}

impl Effect {
    pub fn describe(&self) -> String {
        match self {
            Effect::Copy(text) => format!("Copy({})", crate::util::truncate_chars(text, 80)),
            Effect::OpenUrl(url) => format!("OpenUrl({url})"),
            Effect::OpenPath(path) => format!("OpenPath({})", path.display()),
            Effect::LaunchApp {
                app,
                program,
                args,
                cwd,
            } => {
                let mut out = if let Some(program) = program {
                    format!("LaunchProgram({program}")
                } else if let Some(app) = app {
                    format!("LaunchApp({app}")
                } else {
                    "LaunchApp(<empty>".to_string()
                };
                if !args.is_empty() {
                    out.push_str(&format!(", args={args:?}"));
                }
                if let Some(cwd) = cwd {
                    out.push_str(&format!(", cwd={}", cwd.display()));
                }
                out.push(')');
                out
            }
            Effect::Notify { title, text } => {
                format!(
                    "Notify({title} | {})",
                    crate::util::truncate_chars(text, 80)
                )
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RunOutcome {
    pub effects: Vec<Effect>,
    pub logs: Vec<String>,
    pub errors: Vec<String>,
    pub message: Option<String>,
}

pub fn run_command(
    extension: &Extension,
    command: &Command,
    args: &str,
    keyword: &str,
) -> RunOutcome {
    let mut outcome = RunOutcome::default();
    if command.input == InputMode::Required && args.trim().is_empty() {
        outcome
            .errors
            .push(format!("`{}` requires an argument", command.name));
        return outcome;
    }
    if command.input == InputMode::None && !args.trim().is_empty() {
        outcome
            .errors
            .push(format!("`{}` does not take arguments", command.name));
        return outcome;
    }

    let (actions, substitute) = if let Some(handler) = &command.handler {
        match script::run_handler(extension, command, args, keyword) {
            Ok(script_output) => {
                outcome.logs.extend(script_output.logs);
                outcome.message = script_output.message;
                outcome.logs.push(format!(
                    "handler `{handler}` produced {} action(s)",
                    script_output.actions.len()
                ));
                (script_output.actions, false)
            }
            Err(error) => {
                outcome.logs.push(format!("handler `{handler}` failed"));
                outcome.errors.push(error);
                return outcome;
            }
        }
    } else {
        (command.actions.clone(), true)
    };

    for action in &actions {
        let permission = action.permission();
        if !extension.has_permission(permission) {
            outcome.errors.push(format!(
                "Extension `{}` is missing permission `{permission}`",
                extension.name
            ));
        }
    }
    if !outcome.errors.is_empty() {
        return outcome;
    }

    for action in actions {
        match action {
            ActionSpec::Copy { text } => {
                let value = if substitute {
                    extension.substitute(&text, args, keyword, false)
                } else {
                    text
                };
                if value.is_empty() {
                    outcome.logs.push("copy skipped (empty text)".to_string());
                } else {
                    outcome.effects.push(Effect::Copy(value));
                }
            }
            ActionSpec::OpenUrl { url, encode } => {
                let value = if substitute {
                    extension.substitute(&url, args, keyword, encode)
                } else {
                    url
                };
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    outcome
                        .errors
                        .push("open_url produced an empty URL".to_string());
                } else {
                    outcome.effects.push(Effect::OpenUrl(trimmed.to_string()));
                }
            }
            ActionSpec::OpenPath { path } => {
                let value = if substitute {
                    if path.trim().is_empty() {
                        args.to_string()
                    } else {
                        extension.substitute(&path, args, keyword, false)
                    }
                } else {
                    path
                };
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    outcome
                        .errors
                        .push("open_path produced an empty path".to_string());
                } else {
                    outcome
                        .effects
                        .push(Effect::OpenPath(expand_tilde(trimmed)));
                }
            }
            ActionSpec::LaunchApp {
                app,
                program,
                args: launch_args,
                cwd,
            } => {
                let app = app.map(|value| {
                    if substitute {
                        extension.substitute(&value, args, keyword, false)
                    } else {
                        value
                    }
                });
                let program = program.map(|value| {
                    if substitute {
                        extension.substitute(&value, args, keyword, false)
                    } else {
                        value
                    }
                });
                let launch_args = launch_args
                    .into_iter()
                    .map(|value| {
                        if substitute {
                            extension.substitute(&value, args, keyword, false)
                        } else {
                            value
                        }
                    })
                    .collect();
                let cwd = cwd.and_then(|value| {
                    let value = if substitute {
                        extension.substitute(&value, args, keyword, false)
                    } else {
                        value
                    };
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        let path = expand_tilde(trimmed);
                        Some(if path.is_relative() {
                            extension.dir.join(path)
                        } else {
                            path
                        })
                    }
                });
                if app.as_deref().is_none_or(|value| value.trim().is_empty())
                    && program
                        .as_deref()
                        .is_none_or(|value| value.trim().is_empty())
                {
                    outcome
                        .errors
                        .push("launch_app requires `app` or `program`".to_string());
                } else {
                    outcome.effects.push(Effect::LaunchApp {
                        app,
                        program,
                        args: launch_args,
                        cwd,
                    });
                }
            }
            ActionSpec::Notify { title, text } => {
                let title = if substitute {
                    extension.substitute(&title, args, keyword, false)
                } else {
                    title
                };
                let text = if substitute {
                    extension.substitute(&text, args, keyword, false)
                } else {
                    text
                };
                if title.trim().is_empty() && text.trim().is_empty() {
                    outcome.logs.push("notify skipped (empty text)".to_string());
                } else {
                    outcome.effects.push(Effect::Notify { title, text });
                }
            }
        }
    }
    outcome
}

pub fn resolve_launch(
    app: Option<&str>,
    program: Option<&str>,
    args: &[String],
    cwd: Option<&Path>,
    apps: &[AppEntry],
) -> Result<LaunchTarget, String> {
    if let Some(program) = program.map(str::trim).filter(|value| !value.is_empty()) {
        return Ok(LaunchTarget::Launch {
            program: program.to_string(),
            args: args.to_vec(),
            cwd: cwd.map(Path::to_path_buf),
        });
    }
    let Some(app) = app.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err("launch_app requires `app` or `program`".to_string());
    };
    let lower = app.to_lowercase();
    if let Some(entry) = apps.iter().find(|entry| {
        entry.name_lower == lower
            || entry.name.eq_ignore_ascii_case(app)
            || entry.id.eq_ignore_ascii_case(app)
            || entry.path.to_string_lossy().eq_ignore_ascii_case(app)
    }) {
        return match entry.action() {
            Action::Launch(LaunchSpec {
                program,
                args: mut app_args,
                cwd: app_cwd,
            }) => {
                app_args.extend(args.iter().cloned());
                Ok(LaunchTarget::Launch {
                    program,
                    args: app_args,
                    cwd: cwd.map(Path::to_path_buf).or(app_cwd),
                })
            }
            Action::OpenPath(path) => {
                if args.is_empty() {
                    Ok(LaunchTarget::OpenPath(path))
                } else if path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        matches!(
                            extension.to_ascii_lowercase().as_str(),
                            "exe" | "cmd" | "bat" | "com"
                        )
                    })
                {
                    Ok(LaunchTarget::Launch {
                        program: path.display().to_string(),
                        args: args.to_vec(),
                        cwd: cwd
                            .map(Path::to_path_buf)
                            .or_else(|| path.parent().map(Path::to_path_buf)),
                    })
                } else {
                    Err(format!(
                        "Application shortcut `{app}` does not accept command-line arguments"
                    ))
                }
            }
            _ => Err(format!("Unsupported application action for `{app}`")),
        };
    }
    let path = expand_tilde(app);
    if path.is_file() {
        if args.is_empty() {
            return Ok(LaunchTarget::OpenPath(path));
        }
        return Ok(LaunchTarget::Launch {
            program: path.display().to_string(),
            args: args.to_vec(),
            cwd: cwd.map(Path::to_path_buf),
        });
    }
    Err(format!(
        "Application `{app}` was not found; check Settings › Extensions or use a full `program` path"
    ))
}
