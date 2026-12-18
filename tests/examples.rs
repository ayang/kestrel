//! Checks for the example extension and built-in presets.

use std::path::PathBuf;

use kestrel::extensions::engine::{run_command, Effect};
use kestrel::extensions::presets::{builtin_presets, find_preset};
use kestrel::extensions::Extension;

fn example_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/extensions/text-tools")
}

fn load_text_tools() -> Extension {
    let dir = example_dir();
    let text = std::fs::read_to_string(dir.join("extension.json")).unwrap();
    let mut extension: Extension = serde_json::from_str(&text).unwrap();
    extension.dir = dir;
    let messages = extension.validate();
    assert!(messages.is_empty(), "{messages:?}");
    extension
}

#[test]
fn example_extension_has_multiple_script_commands() {
    let extension = load_text_tools();
    assert_eq!(extension.commands.len(), 2);
    assert_eq!(extension.commands[0].handler.as_deref(), Some("upper"));
    assert_eq!(extension.commands[1].handler.as_deref(), Some("reverse"));
}

#[test]
fn presets_cover_ai_sites_and_local_agents() {
    let ids: Vec<&str> = builtin_presets().iter().map(|preset| preset.id).collect();
    assert!(ids.contains(&"ai.deepseek"));
    assert!(ids.contains(&"ai.chatgpt"));
    assert!(ids.contains(&"ai.doubao"));
    assert!(ids.contains(&"ai.qwen"));
    assert!(ids.contains(&"agent.workbuddy"));
    assert!(ids.contains(&"agent.deepseek-harness"));
    assert_eq!(
        find_preset("dsh").unwrap().app_name(),
        Some("DeepSeek Harness")
    );
}

#[test]
fn builtin_preset_actions_are_declarative_and_validated() {
    let extension = find_preset("deepseek").unwrap().manifest();
    let command = extension.command("open").unwrap();
    let outcome = run_command(&extension, command, "hello world", "ds");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        outcome.effects,
        vec![
            Effect::Copy("hello world".into()),
            Effect::OpenUrl("https://chat.deepseek.com/".into())
        ]
    );
    let outcome = run_command(&extension, command, "", "ds");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(
        outcome.effects,
        vec![Effect::OpenUrl("https://chat.deepseek.com/".into())]
    );

    let workbuddy = find_preset("workbuddy").unwrap().manifest();
    let outcome = run_command(
        &workbuddy,
        workbuddy.command("open").unwrap(),
        "hello",
        "workbuddy",
    );
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.effects.len(), 2);
    assert!(matches!(
        outcome.effects[1],
        Effect::LaunchApp { ref app, .. } if app.as_deref() == Some("WorkBuddy AI")
    ));
}

#[test]
fn example_javascript_commands_run_with_permissions() {
    let extension = load_text_tools();
    let upper = extension.command("upper").unwrap();
    let outcome = run_command(&extension, upper, "hello", "text upper");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.effects[0], Effect::Copy("HELLO".into()));
    assert!(matches!(
        outcome.effects[1],
        Effect::Notify { ref title, .. } if title == "Text Tools"
    ));

    let reverse = extension.command("reverse").unwrap();
    let outcome = run_command(&extension, reverse, "abc", "text reverse");
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.effects, vec![Effect::Copy("cba".into())]);

    let mut unnamed = extension.clone();
    unnamed.permissions.clear();
    let outcome = run_command(&unnamed, upper, "hello", "text upper");
    assert!(
        outcome
            .errors
            .iter()
            .any(|error| error.contains("clipboard.write")),
        "{:?}",
        outcome.errors
    );
    assert!(outcome.effects.is_empty());
}
