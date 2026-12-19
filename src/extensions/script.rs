use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use crate::extensions::model::{ActionSpec, Command, Extension};
use crate::platform::paths;
use crate::util::atomic_write;

#[derive(Clone, Debug, Default)]
pub struct ScriptOutput {
    pub actions: Vec<ActionSpec>,
    pub message: Option<String>,
    pub logs: Vec<String>,
}

const MAX_READ_BYTES: usize = 1_048_576;
const MAX_FETCH_BYTES: usize = 1_048_576;
const MAX_STORAGE_BYTES: usize = 262_144;

fn json_error(message: impl Into<String>) -> String {
    serde_json::json!({"ok": false, "error": message.into()}).to_string()
}

fn read_text_file(extension_dir: &Path, path: &str, max_bytes: f64, allowed: bool) -> String {
    if !allowed {
        return json_error("Extension is missing permission `filesystem.read`");
    }
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return json_error("readTextFile requires a path");
    }
    let expanded = crate::util::expand_tilde(trimmed);
    let path = if expanded.is_absolute() {
        expanded
    } else {
        extension_dir.join(expanded)
    };
    let limit = if max_bytes.is_finite() && max_bytes > 0.0 {
        (max_bytes as usize).min(MAX_READ_BYTES)
    } else {
        65_536
    };
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) => return json_error(format!("Cannot read {}: {error}", path.display())),
    };
    if metadata.is_dir() {
        return json_error(format!("{} is a directory", path.display()));
    }
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        Err(error) => return json_error(format!("Cannot open {}: {error}", path.display())),
    };
    let mut buffer = Vec::new();
    if let Err(error) = file.take(limit as u64 + 1).read_to_end(&mut buffer) {
        return json_error(format!("Cannot read {}: {error}", path.display()));
    }
    let truncated = buffer.len() > limit;
    if truncated {
        buffer.truncate(limit);
    }
    let content = String::from_utf8_lossy(&buffer).into_owned();
    serde_json::json!({"ok": true, "content": content, "truncated": truncated}).to_string()
}

fn host_fetch(url: &str, options_json: &str, allowed: bool) -> String {
    if !allowed {
        return json_error("Extension is missing permission `network`");
    }
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return json_error("Only http:// and https:// URLs are allowed");
    }
    let options: serde_json::Value =
        serde_json::from_str(options_json).unwrap_or(serde_json::Value::Null);
    let method = options
        .get("method")
        .and_then(|value| value.as_str())
        .unwrap_or("GET")
        .trim()
        .to_ascii_uppercase();
    if !matches!(
        method.as_str(),
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD"
    ) {
        return json_error(format!("Unsupported HTTP method `{method}`"));
    }
    let timeout_ms = options
        .get("timeoutMs")
        .and_then(|value| value.as_u64())
        .unwrap_or(10_000)
        .clamp(500, 30_000);
    let max_bytes = options
        .get("maxBytes")
        .and_then(|value| value.as_u64())
        .unwrap_or(65_536)
        .clamp(1, MAX_FETCH_BYTES as u64) as usize;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(timeout_ms))
        .build();
    let mut request = agent.request(&method, url);
    if let Some(headers) = options.get("headers").and_then(|value| value.as_object()) {
        for (name, value) in headers {
            if let Some(value) = value.as_str() {
                request = request.set(name, value);
            }
        }
    }
    let result = match options.get("body").and_then(|value| value.as_str()) {
        Some(body) => request.send_string(body),
        None => request.call(),
    };
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(error) => return json_error(format!("Request failed: {error}")),
    };
    let status = response.status();
    let content_type = response.content_type().to_string();
    let mut buffer = Vec::new();
    if let Err(error) = response
        .into_reader()
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut buffer)
    {
        return json_error(format!("Could not read response: {error}"));
    }
    let truncated = buffer.len() > max_bytes;
    if truncated {
        buffer.truncate(max_bytes);
    }
    let body = String::from_utf8_lossy(&buffer).into_owned();
    serde_json::json!({
        "ok": true,
        "status": status,
        "httpOk": (200..400).contains(&status),
        "contentType": content_type,
        "body": body,
        "truncated": truncated
    })
    .to_string()
}

fn load_storage(path: &Path) -> serde_json::Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(|value| value.is_object())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn save_storage(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("Cannot encode storage: {error}"))?;
    if bytes.len() > MAX_STORAGE_BYTES {
        return Err(format!(
            "Extension storage exceeds {} KiB",
            MAX_STORAGE_BYTES / 1024
        ));
    }
    atomic_write(path, &bytes).map_err(|error| format!("Cannot write extension storage: {error}"))
}

pub fn run_handler(
    extension: &Extension,
    command: &Command,
    args: &str,
    keyword: &str,
) -> Result<ScriptOutput, String> {
    let data_dir = paths::extension_data_dir(&extension.id);
    let cache_dir = paths::extension_cache_dir(&extension.id);
    run_handler_with_dirs(extension, command, args, keyword, &data_dir, &cache_dir)
}

fn run_handler_with_dirs(
    extension: &Extension,
    command: &Command,
    args: &str,
    keyword: &str,
    data_dir: &Path,
    cache_dir: &Path,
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

    let _ = fs::create_dir_all(data_dir);
    let _ = fs::create_dir_all(cache_dir);

    let storage_path = data_dir.join("storage.json");
    let permissions: HashSet<String> = extension
        .permissions
        .iter()
        .map(|permission| permission.to_ascii_lowercase())
        .collect();
    let can_read_file = permissions.contains("filesystem.read");
    let can_fetch = permissions.contains("network");
    let can_storage = permissions.contains("storage");
    let storage = if can_storage {
        load_storage(&storage_path)
    } else {
        serde_json::json!({})
    };
    let storage_json = serde_json::to_string(&storage).unwrap_or_else(|_| "{}".into());
    let permissions_json =
        serde_json::to_string(&permissions.iter().cloned().collect::<Vec<String>>())
            .unwrap_or_else(|_| "[]".into());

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
  const __k_storage = {storage_json};
  const __k_permissions = {permissions_json};
  function __k_require(permission) {{
    if (!__k_permissions.includes(String(permission).toLowerCase())) {{
      throw new Error("Extension is missing permission `" + permission + "`");
    }}
  }}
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
    }},
    readTextFile(path, maxBytes) {{
      __k_require("filesystem.read");
      const result = JSON.parse(__k_host_read_text(String(path ?? ""), Number(maxBytes) || 0));
      if (!result.ok) {{
        throw new Error(result.error || "readTextFile failed");
      }}
      return result.content;
    }},
    fetch(url, options) {{
      __k_require("network");
      const result = JSON.parse(__k_host_fetch(String(url ?? ""), JSON.stringify(options || {{}})));
      if (result.error) {{
        throw new Error(result.error);
      }}
      return {{
        ok: Boolean(result.httpOk),
        status: Number(result.status),
        body: String(result.body ?? ""),
        contentType: String(result.contentType ?? ""),
        truncated: Boolean(result.truncated)
      }};
    }},
    storage: Object.freeze({{
      get(key) {{
        __k_require("storage");
        const name = String(key);
        return Object.prototype.hasOwnProperty.call(__k_storage, name) ? __k_storage[name] : null;
      }},
      set(key, value) {{
        __k_require("storage");
        __k_storage[String(key)] = value;
        return true;
      }},
      remove(key) {{
        __k_require("storage");
        delete __k_storage[String(key)];
        return true;
      }},
      keys() {{
        __k_require("storage");
        return Object.keys(__k_storage);
      }}
    }})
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
    return JSON.stringify({{ actions: __k_actions, message: __k_message, logs: __k_logs, storage: __k_storage }});
  }} catch (__k_error) {{
    return JSON.stringify({{
      actions: [],
      message: null,
      logs: __k_logs,
      storage: null,
      error: String((__k_error && (__k_error.message || __k_error)) || "Script error") +
        ((__k_error && __k_error.stack) ? "\n" + __k_error.stack : "")
    }});
  }}
}})()"#,
        context_json = context_json,
        storage_json = storage_json,
        permissions_json = permissions_json,
        script = script,
        handler_ident = handler,
        handler_literal = handler_literal
    );

    let runtime = rquickjs::Runtime::new()
        .map_err(|error| format!("Could not create JavaScript runtime: {error}"))?;
    let context = rquickjs::Context::full(&runtime)
        .map_err(|error| format!("Could not create JavaScript context: {error}"))?;
    let script_dir = extension.dir.clone();
    let output: String = context
        .with(|ctx| -> rquickjs::Result<String> {
            let read_dir = script_dir.clone();
            let read_fn = rquickjs::Function::new(
                ctx.clone(),
                move |path: String, max_bytes: f64| -> String {
                    read_text_file(&read_dir, &path, max_bytes, can_read_file)
                },
            )?;
            ctx.globals().set("__k_host_read_text", read_fn)?;
            let fetch_fn = rquickjs::Function::new(
                ctx.clone(),
                move |url: String, options: String| -> String {
                    host_fetch(&url, &options, can_fetch)
                },
            )?;
            ctx.globals().set("__k_host_fetch", fetch_fn)?;
            let value: String = ctx.eval(source)?;
            Ok(value)
        })
        .map_err(|error| format!("Script failed: {error}"))?;

    let value: serde_json::Value = serde_json::from_str(&output)
        .map_err(|error| format!("Script returned invalid JSON: {error}"))?;
    if let Some(error) = value.get("error").and_then(|value| value.as_str()) {
        return Err(format!("Script error: {error}"));
    }
    if can_storage {
        if let Some(updated) = value.get("storage") {
            if updated.is_object() && updated != &storage {
                save_storage(&storage_path, updated)?;
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::model::InputMode;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "kestrel-script-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_extension(dir: &Path, permissions: Vec<String>, script: &str) -> (Extension, Command) {
        fs::write(dir.join("main.js"), script).unwrap();
        let extension = Extension {
            id: "dev.kestrel.test".into(),
            name: "Test".into(),
            keywords: vec!["t".into()],
            permissions,
            main: Some("main.js".into()),
            dir: dir.to_path_buf(),
            ..Default::default()
        };
        let command = Command {
            id: "run".into(),
            name: "Run".into(),
            keywords: vec!["t".into()],
            input: InputMode::Optional,
            handler: Some("run".into()),
            ..Default::default()
        };
        (extension, command)
    }

    #[test]
    fn read_text_file_is_bounded_and_permission_gated() {
        let dir = temp_dir("read");
        fs::write(dir.join("note.txt"), "hello world").unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&read_text_file(&dir, "note.txt", 5.0, true)).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["content"], "hello");
        assert_eq!(value["truncated"], true);
        let absolute = dir.join("note.txt").display().to_string();
        let value: serde_json::Value =
            serde_json::from_str(&read_text_file(&dir, &absolute, 0.0, true)).unwrap();
        assert_eq!(value["content"], "hello world");
        let denied: serde_json::Value =
            serde_json::from_str(&read_text_file(&dir, "note.txt", 0.0, false)).unwrap();
        assert_eq!(denied["ok"], false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fetch_reads_local_http_and_checks_scheme() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = "pong";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let url = format!("http://{addr}/ping");
        let value: serde_json::Value = serde_json::from_str(&host_fetch(&url, "{}", true)).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["status"], 200);
        assert_eq!(value["httpOk"], true);
        assert_eq!(value["body"], "pong");
        server.join().unwrap();
        let denied: serde_json::Value =
            serde_json::from_str(&host_fetch(&url, "{}", false)).unwrap();
        assert!(denied["error"].as_str().unwrap().contains("network"));
        let scheme: serde_json::Value =
            serde_json::from_str(&host_fetch("file:///etc/hosts", "{}", true)).unwrap();
        assert!(scheme["error"].as_str().unwrap().contains("http"));
    }

    #[test]
    fn storage_persists_between_script_runs() {
        let dir = temp_dir("storage");
        let data = temp_dir("storage-data");
        let cache = temp_dir("storage-cache");
        let script = r#"
function run(ctx) {
  const previous = kestrel.storage.get("count");
  const next = (typeof previous === "number" ? previous : 0) + 1;
  kestrel.storage.set("count", next);
  kestrel.storage.set("last", ctx.query);
  return { message: "count=" + next + " keys=" + kestrel.storage.keys().length };
}
"#;
        let (extension, command) = test_extension(&dir, vec!["storage".into()], script);
        let output =
            run_handler_with_dirs(&extension, &command, "first", "t", &data, &cache).unwrap();
        assert_eq!(output.message.as_deref(), Some("count=1 keys=2"));
        let output =
            run_handler_with_dirs(&extension, &command, "second", "t", &data, &cache).unwrap();
        assert_eq!(output.message.as_deref(), Some("count=2 keys=2"));
        let stored = load_storage(&data.join("storage.json"));
        assert_eq!(stored["count"], 2);
        assert_eq!(stored["last"], "second");

        let (denied, denied_command) = test_extension(&dir, Vec::new(), script);
        let error = run_handler_with_dirs(&denied, &denied_command, "", "t", &data, &cache)
            .expect_err("missing storage permission must fail");
        assert!(error.contains("storage"), "{error}");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&data);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn read_text_file_and_fetch_are_exposed_to_scripts() {
        use std::io::{Read, Write};
        let dir = temp_dir("js-host");
        let data = temp_dir("js-host-data");
        let cache = temp_dir("js-host-cache");
        fs::write(dir.join("data.txt"), "file-content").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = "net-content";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let script = format!(
            r#"
function run(ctx) {{
  const local = kestrel.readTextFile("data.txt");
  const response = kestrel.fetch("http://{addr}/x");
  kestrel.copy(local + "+" + response.body + "+" + response.status);
  return {{ message: "ok" }};
}}
"#
        );
        let (extension, command) = test_extension(
            &dir,
            vec![
                "filesystem.read".into(),
                "network".into(),
                "clipboard.write".into(),
            ],
            &script,
        );
        let output = run_handler_with_dirs(&extension, &command, "", "t", &data, &cache).unwrap();
        assert_eq!(
            output.actions,
            vec![ActionSpec::Copy {
                text: "file-content+net-content+200".into()
            }]
        );
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&data);
        let _ = fs::remove_dir_all(&cache);
    }
}
