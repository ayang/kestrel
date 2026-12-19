use crate::extensions::model::{ActionSpec, Command, Extension, InputMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetTarget {
    Url(&'static str),
    App(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub keywords: &'static [&'static str],
    pub target: PresetTarget,
}

impl Preset {
    pub fn app_name(&self) -> Option<&'static str> {
        match self.target {
            PresetTarget::App(name) => Some(name),
            PresetTarget::Url(_) => None,
        }
    }

    pub fn manifest(&self) -> Extension {
        let actions = match self.target {
            PresetTarget::Url(url) => vec![
                ActionSpec::Copy {
                    text: "{query}".to_string(),
                },
                ActionSpec::OpenUrl {
                    url: url.to_string(),
                    encode: true,
                },
            ],
            PresetTarget::App(app) => vec![
                ActionSpec::Copy {
                    text: "{query}".to_string(),
                },
                ActionSpec::LaunchApp {
                    app: Some(app.to_string()),
                    program: None,
                    args: Vec::new(),
                    cwd: None,
                },
            ],
        };
        let permissions = actions
            .iter()
            .map(ActionSpec::permission)
            .map(str::to_string)
            .collect();
        Extension {
            schema: 1,
            id: self.id.to_string(),
            name: self.name.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            description: self.description.to_string(),
            author: "Kestrel".to_string(),
            keywords: self
                .keywords
                .iter()
                .map(|value| value.to_string())
                .collect(),
            permissions,
            main: None,
            commands: vec![Command {
                id: "open".to_string(),
                name: self.name.to_string(),
                description: self.description.to_string(),
                keywords: self
                    .keywords
                    .iter()
                    .map(|value| value.to_string())
                    .collect(),
                input: InputMode::Optional,
                actions,
                handler: None,
                completions: Vec::new(),
            }],
            dir: Default::default(),
            warnings: Vec::new(),
        }
    }
}

pub const BUILTIN_PRESETS: &[Preset] = &[
    Preset {
        id: "ai.deepseek",
        name: "DeepSeek",
        description: "Open DeepSeek and copy the query to the clipboard",
        keywords: &["ds", "deepseek"],
        target: PresetTarget::Url("https://chat.deepseek.com/"),
    },
    Preset {
        id: "ai.chatgpt",
        name: "ChatGPT",
        description: "Open ChatGPT and copy the query to the clipboard",
        keywords: &["gpt", "chatgpt"],
        target: PresetTarget::Url("https://chatgpt.com/"),
    },
    Preset {
        id: "ai.doubao",
        name: "Doubao",
        description: "Open Doubao and copy the query to the clipboard",
        keywords: &["db", "doubao"],
        target: PresetTarget::Url("https://www.doubao.com/chat/"),
    },
    Preset {
        id: "ai.qwen",
        name: "Qwen",
        description: "Open Qwen and copy the query to the clipboard",
        keywords: &["qw", "qwen", "qianwen"],
        target: PresetTarget::Url("https://chat.qwen.ai/"),
    },
    Preset {
        id: "agent.workbuddy",
        name: "WorkBuddy AI",
        description: "Launch the installed WorkBuddy AI app and copy the query",
        keywords: &["wb", "workbuddy"],
        target: PresetTarget::App("WorkBuddy AI"),
    },
    Preset {
        id: "agent.deepseek-harness",
        name: "DeepSeek Harness (dsh)",
        description: "Launch the installed DeepSeek Harness app and copy the query",
        keywords: &["dsh", "harness"],
        target: PresetTarget::App("DeepSeek Harness"),
    },
];

pub fn builtin_presets() -> &'static [Preset] {
    BUILTIN_PRESETS
}

pub fn find_preset(query: &str) -> Option<Preset> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    BUILTIN_PRESETS.iter().copied().find(|preset| {
        preset.id.eq_ignore_ascii_case(&query)
            || preset.name.eq_ignore_ascii_case(&query)
            || preset
                .keywords
                .iter()
                .any(|keyword| keyword.eq_ignore_ascii_case(&query))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_are_valid_and_include_local_agents() {
        for preset in builtin_presets() {
            let mut manifest = preset.manifest();
            let messages = manifest.validate();
            assert!(messages.is_empty(), "{}: {messages:?}", preset.id);
            assert!(manifest.is_usable());
        }
        let workbuddy = find_preset("workbuddy").unwrap();
        assert_eq!(workbuddy.app_name(), Some("WorkBuddy AI"));
        let dsh = find_preset("dsh").unwrap();
        assert_eq!(dsh.app_name(), Some("DeepSeek Harness"));
    }

    #[test]
    fn url_preset_copies_query_then_opens_site() {
        let manifest = find_preset("ds").unwrap().manifest();
        let command = manifest.command("open").unwrap();
        assert_eq!(command.actions.len(), 2);
        assert!(matches!(command.actions[0], ActionSpec::Copy { .. }));
        assert!(matches!(command.actions[1], ActionSpec::OpenUrl { .. }));
    }
}
