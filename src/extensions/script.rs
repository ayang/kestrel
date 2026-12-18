use std::fs;

use crate::extensions::model::{ActionSpec, Command, Extension};
use crate::platform::paths;

#[derive(Clone, Debug, Default)]
pub struct ScriptOutput {
    pub actions: Vec<ActionSpec>,
    pub message: Option<String>,
    pub logs: Vec<String>,
}

pub fn run_handler(
    extension: &Extension,
    command: &Command,
    args: &str,
    keyword: &str,
) -> Result<ScriptOutput, String> {
    let handler = command
        .handler
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Command `{}` has no handler", command.id))?;
    if !handler
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
        || handler.chars().next().is_some_and(|ch| ch.is_ascii_digit())
    {
        return Err(format!("Invalid script handler name `{handler}`"));
    }
    let main = extension
        .main
        .as_deref()
        .ok_or_else(|| "Extension has no `main` JavaScript file".to_string())?;
    let script_path = extension.dir.join(main);
    let script = fs::read_to_string(&script_path)
        .map_err(|error| format!("Cannot read {}: {error}", script_path.display()))?;

    let data_dir = paths::extension_data_dir(&extension.id);
    let cache_dir = paths::extension_cache_dir(&extension.id);
    let _ = fs::create_dir_all(&data_dir);
    let _ = fs::create_dir_all(&cache_dir);

    let context = serde_json::json!({
        "query": args,
        "arg": args,
        "keyword": keyword,
        "extensionId": extension.id,
        "extensionName": extension.name,
        "extensionDir": extension.dir.display().to_string(),
        "dataDir": data_dir.display().to_string(),
        "cacheDir": cache_dir.display().to_string(),
    });
    let context_json = serde_json::to_string(&context)
        .map_err(|error| format!("Could not encode script context: {error}"))?;
    let handler_literal = serde_json::to_string(handler).unwrap_or_else(|_| "\"handler\"".into());
    let source = format!(
        r#"(function() {{
  const __k_ctx = {context_json};
  const __k_effects = [];
  const __k_logs = [];
  const kestrel = Object.freeze({{
    copy(text) {{
      __k_effects.push({{ type: "copy", text: String(text ?? "") }});
      return true;
    }},
    notify(title, text) {{
      __k_effects.push({{ type: "notify", title: String(title ?? ""), text: String(text ?? "") }});
      return true;
    }},
    openUrl(url, encode) {{
      __k_effects.push({{ type: "open_url", url: String(url ?? ""), encode: encode !== false }});
      return true;
    }},
    openPath(path) {{
      __k_effects.push({{ type: "open_path", path: String(path ?? "") }});
      return true;
    }},
    launchApp(app, args) {{
      __k_effects.push({{
        type: "launch_app",
        app: String(app ?? ""),
        args: Array.isArray(args) ? args.map(String) : []
      }});
      return true;
    }},
    log(message) {{
      __k_logs.push(String(message ?? ""));
      return true;
    }}
  }});
  try {{
{script}
    if (typeof {handler_ident} !== "function") {{
      throw new Error("Handler " + {handler_literal} + " is not defined");
    }}
    const __k_value = {handler_ident}(__k_ctx);
    let __k_actions = __k_effects.slice();
    let __k_message = null;
    if (__k_value && typeof __k_value === "object") {{
      if (Array.isArray(__k_value.actions)) {{
        __k_actions = __k_actions.concat(__k_value.actions);
      }}
      if (__k_value.message !== undefined && __k_value.message !== null) {{
        __k_message = String(__k_value.message);
      }}
    }} else if (typeof __k_value === "string") {{
      __k_message = __k_value;
    }}
    return JSON.stringify({{ actions: __k_actions, message: __k_message, logs: __k_logs }});
  }} catch (__k_error) {{
    return JSON.stringify({{
      actions: [],
      message: null,
      logs: __k_logs,
      error: String((__k_error && __k_error.stack) || __k_error)
    }});
  }}
}})()"#,
        context_json = context_json,
        script = script,
        handler_ident = handler,
        handler_literal = handler_literal
    );

    let runtime = rquickjs::Runtime::new()
        .map_err(|error| format!("Could not create JavaScript runtime: {error}"))?;
    let context = rquickjs::Context::full(&runtime)
        .map_err(|error| format!("Could not create JavaScript context: {error}"))?;
    let output: String = context
        .with(|ctx| ctx.eval(source))
        .map_err(|error| format!("Script failed: {error}"))?;

    let value: serde_json::Value = serde_json::from_str(&output)
        .map_err(|error| format!("Script returned invalid JSON: {error}"))?;
    if let Some(error) = value.get("error").and_then(|value| value.as_str()) {
        return Err(format!("Script error: {error}"));
    }
    let mut actions = Vec::new();
    if let Some(values) = value.get("actions").and_then(|value| value.as_array()) {
        for item in values {
            let action: ActionSpec = serde_json::from_value(item.clone())
                .map_err(|error| format!("Script returned an invalid action: {error}"))?;
            actions.push(action);
        }
    }
    let message = value
        .get("message")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    let logs = value
        .get("logs")
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(ScriptOutput {
        actions,
        message,
        logs,
    })
}
