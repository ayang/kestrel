use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Find an executable on PATH. This does not spawn a shell and is cheap enough
/// to use while checking which optional helpers are available.
pub fn find_in_path(program: &str) -> Option<PathBuf> {
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        return candidate.is_file().then(|| candidate.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let direct = dir.join(program);
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
            for ext in pathext.split(';').filter(|ext| !ext.is_empty()) {
                let with_ext = dir.join(format!("{program}{ext}"));
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
    }
    None
}

pub fn command_exists(program: &str) -> bool {
    find_in_path(program).is_some()
}

/// Open a file, folder, application bundle or URL with the platform handler.
pub fn open_path(path: &Path) -> Result<(), String> {
    open::that_detached(path).map_err(|error| format!("Could not open {}: {error}", path.display()))
}

pub fn open_url(url: &str) -> Result<(), String> {
    open::that_detached(url).map_err(|error| format!("Could not open URL: {error}"))
}

/// Reveal a file in the platform file manager, falling back to opening its
/// parent folder when selection support is unavailable.
pub fn reveal_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open")
            .arg("-R")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return match status {
            Ok(status) if status.success() => Ok(()),
            _ => open_path(path.parent().unwrap_or(path)),
        };
    }
    #[cfg(windows)]
    {
        // Spawn and return immediately: explorer.exe may take a while to
        // forward the request to the running shell, and the UI must stay
        // responsive.
        let spawned = Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(_) => Ok(()),
            Err(_) => open_path(path.parent().unwrap_or(path)),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        for (program, args) in [
            (
                "nautilus",
                vec!["--select".to_string(), path.display().to_string()],
            ),
            (
                "dolphin",
                vec!["--select".to_string(), path.display().to_string()],
            ),
            ("nemo", vec![path.display().to_string()]),
        ] {
            if command_exists(program) {
                let spawned = Command::new(program)
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                if spawned.is_ok() {
                    return Ok(());
                }
            }
        }
        open_path(target)
    }
}

/// Open the platform's "Open With" chooser when available. Linux desktops do
/// not expose a portable chooser command, so this falls back to the default
/// handler there; Windows uses the shell's OpenAs dialog.
pub fn open_with(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let spawned = Command::new("rundll32.exe")
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(_) => Ok(()),
            Err(_) => open_path(path),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let script = "on run argv\nset f to POSIX file (item 1 of argv)\ntell application \"Finder\" to open f using (choose application)\nend run";
        let spawned = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        return match spawned {
            Ok(_) => Ok(()),
            Err(_) => open_path(path),
        };
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if command_exists("mimeopen") {
            let spawned = Command::new("mimeopen")
                .args(["-a", "--"])
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if spawned.is_ok() {
                return Ok(());
            }
        }
        open_path(path)
    }
}

/// Spawn a detached application process. Stdio is routed to the null device so
/// child output can never leak into the launcher (or block it).
pub fn launch(program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let extension = Path::new(program)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        if matches!(extension.as_deref(), Some("lnk") | Some("url")) {
            // Shortcuts are shell objects, not direct executables.
            return open::that_detached(program)
                .map_err(|error| format!("Could not launch {program}: {error}"));
        }
        // Not every launcher target is a console app, but this only prevents an
        // empty console window from flashing up.
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not launch {program}: {error}"))
}

/// Quote a single shell word (used for the selected shell path in the wrapper).
#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Build a shell script that runs an explicit command and then leaves the user
/// in an interactive shell so the terminal does not disappear on completion.
#[cfg(unix)]
fn terminal_shell_script(shell: &str, command: Option<&str>) -> String {
    let shell = shell_quote(shell);
    match command.map(str::trim).filter(|value| !value.is_empty()) {
        Some(command) => format!(
            "{command}\n__kestrel_status=$?\nprintf '\\n[Kestrel] command exited with status %s\\n' \"$__kestrel_status\"\nexec {shell} -i"
        ),
        None => format!("exec {shell} -i"),
    }
}

/// Priority: explicit setting → `$SHELL` (the user's login shell) → `/bin/sh`.
#[cfg(unix)]
fn resolve_unix_shell(configured: &str) -> Result<String, String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        if command_exists(configured) {
            return Ok(configured.to_string());
        }
        return Err(format!(
            "Configured shell `{configured}` was not found; update Settings › General or clear the setting to auto-detect"
        ));
    }
    if let Ok(env_shell) = std::env::var("SHELL") {
        let env_shell = env_shell.trim();
        if !env_shell.is_empty() && command_exists(env_shell) {
            return Ok(env_shell.to_string());
        }
    }
    if Path::new("/bin/sh").is_file() {
        return Ok("/bin/sh".to_string());
    }
    Ok("sh".to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn resolve_unix_terminal(configured: &str) -> Result<String, String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        if command_exists(configured) {
            return Ok(configured.to_string());
        }
        return Err(format!(
            "Configured terminal `{configured}` was not found; update Settings › General or clear the setting to auto-detect"
        ));
    }
    if let Ok(env_terminal) = std::env::var("TERMINAL") {
        let env_terminal = env_terminal.trim();
        if !env_terminal.is_empty() && command_exists(env_terminal) {
            return Ok(env_terminal.to_string());
        }
    }
    for candidate in [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "kitty",
        "alacritty",
        "xfce4-terminal",
        "mate-terminal",
        "foot",
        "wezterm",
        "lxterminal",
        "tilix",
        "xterm",
    ] {
        if command_exists(candidate) {
            return Ok(candidate.to_string());
        }
    }
    Err(
        "No terminal emulator was found. Install one or set `terminal` in Settings › General."
            .into(),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn unix_terminal_args(program: &str, shell: &str, script: &str) -> Vec<String> {
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
        .to_ascii_lowercase();
    match name.as_str() {
        "gnome-terminal" | "gnome-terminal.wrapper" | "kgx" => {
            vec!["--".into(), shell.into(), "-c".into(), script.into()]
        }
        "kitty" | "foot" => vec![shell.into(), "-c".into(), script.into()],
        "wezterm" | "wezterm-gui" => vec![
            "start".into(),
            "--".into(),
            shell.into(),
            "-c".into(),
            script.into(),
        ],
        "xfce4-terminal" | "mate-terminal" => {
            vec!["-x".into(), shell.into(), "-c".into(), script.into()]
        }
        _ => vec!["-e".into(), shell.into(), "-c".into(), script.into()],
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch_in_terminal_linux(
    command: Option<&str>,
    configured_terminal: &str,
    configured_shell: &str,
) -> Result<(), String> {
    let program = resolve_unix_terminal(configured_terminal)?;
    let shell = resolve_unix_shell(configured_shell)?;
    let script = terminal_shell_script(&shell, command);
    let args = unix_terminal_args(&program, &shell, &script);
    Command::new(&program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open terminal `{program}`: {error}"))
}

#[cfg(target_os = "macos")]
fn launch_in_terminal_macos(
    command: Option<&str>,
    configured_terminal: &str,
    configured_shell: &str,
) -> Result<(), String> {
    let configured = configured_terminal.trim();
    let app = if configured.is_empty() {
        std::env::var("TERMINAL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Terminal".to_string())
    } else {
        configured.to_string()
    };
    let shell = resolve_unix_shell(configured_shell)?;
    let script = terminal_shell_script(&shell, command);
    let command_line = format!("exec {} -c {}", shell_quote(&shell), shell_quote(&script));
    let escape = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
    let applescript = format!(
        "tell application \"{}\" to do script \"{}\"",
        escape(&app),
        escape(&command_line)
    );
    Command::new("osascript")
        .arg("-e")
        .arg(applescript)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open terminal: {error}"))
}

#[cfg(windows)]
fn resolve_windows_shell(configured: &str) -> Result<String, String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        if !command_exists(configured) {
            return Err(format!(
                "Configured shell `{configured}` was not found; update Settings › General or clear the setting to auto-detect"
            ));
        }
        return Ok(find_in_path(configured)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| configured.to_string()));
    }
    if let Some(comspec) = std::env::var("COMSPEC")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        return Ok(comspec);
    }
    Ok(find_in_path("cmd")
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cmd.exe".to_string()))
}

#[cfg(windows)]
fn windows_shell_args(shell: &str, command: Option<&str>) -> Vec<String> {
    let name = Path::new(shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(shell)
        .to_ascii_lowercase();
    match name.as_str() {
        "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe" => {
            let mut args = vec!["-NoExit".to_string()];
            if let Some(command) = command {
                args.push("-Command".into());
                args.push(command.to_string());
            }
            args
        }
        _ => command
            .map(|command| vec!["/K".to_string(), command.to_string()])
            .unwrap_or_default(),
    }
}

#[cfg(windows)]
fn windows_terminal_args(program: &str, shell: &str, shell_args: &[String]) -> Vec<String> {
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
        .to_ascii_lowercase();
    match name.as_str() {
        "wt" | "wt.exe" => {
            let mut args = vec!["new-tab".to_string(), shell.to_string()];
            args.extend_from_slice(shell_args);
            args
        }
        _ => {
            let mut args = vec!["-e".to_string(), shell.to_string()];
            args.extend_from_slice(shell_args);
            args
        }
    }
}

#[cfg(windows)]
fn launch_in_terminal_windows(
    command: Option<&str>,
    configured_terminal: &str,
    configured_shell: &str,
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let command = command.map(str::trim).filter(|value| !value.is_empty());
    let shell = resolve_windows_shell(configured_shell)?;
    let shell_args = windows_shell_args(&shell, command);
    let configured_terminal = configured_terminal.trim();
    let terminal = if !configured_terminal.is_empty() {
        if !command_exists(configured_terminal) {
            return Err(format!(
                "Configured terminal `{configured_terminal}` was not found; update Settings › General or clear the setting to auto-detect"
            ));
        }
        Some(
            find_in_path(configured_terminal)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_else(|| configured_terminal.to_string()),
        )
    } else if let Some(env_terminal) = std::env::var("TERMINAL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && command_exists(value))
    {
        Some(
            find_in_path(&env_terminal)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or(env_terminal),
        )
    } else {
        find_in_path("wt").map(|path| path.to_string_lossy().into_owned())
    };
    let (program, args) = match terminal {
        Some(terminal) => {
            let name = Path::new(&terminal)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&terminal)
                .to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe"
            ) {
                let args = windows_shell_args(&terminal, command);
                (terminal, args)
            } else {
                let args = windows_terminal_args(&terminal, &shell, &shell_args);
                (terminal, args)
            }
        }
        None => (shell, shell_args),
    };
    Command::new(&program)
        .args(&args)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not open terminal `{program}`: {error}"))
}

/// Launch an explicit user command in an external terminal emulator, or open an
/// interactive terminal when `command` is empty. The terminal and shell can be
/// configured in settings; when empty they are auto-detected (Unix shell:
/// configured → `$SHELL` → `/bin/sh`; Windows shell: configured → `%COMSPEC%` →
/// `cmd.exe`).
pub fn launch_in_terminal(
    command: Option<&str>,
    configured_terminal: &str,
    configured_shell: &str,
) -> Result<(), String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        launch_in_terminal_linux(command, configured_terminal, configured_shell)
    }
    #[cfg(target_os = "macos")]
    {
        launch_in_terminal_macos(command, configured_terminal, configured_shell)
    }
    #[cfg(windows)]
    {
        launch_in_terminal_windows(command, configured_terminal, configured_shell)
    }
}

/// The platform shell used for user-entered commands and imported scripts.
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        resolve_windows_shell("").unwrap_or_else(|_| "cmd.exe".to_string())
    }
    #[cfg(unix)]
    {
        resolve_unix_shell("").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

/// Build a CommandSpec-compatible shell invocation. Used by the importer and
/// by the explicit `>` command box.
pub fn shell_args(command: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["/C".to_string(), command.to_string()]
    }
    #[cfg(not(windows))]
    {
        vec!["-c".to_string(), command.to_string()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_common_shell() {
        // Every supported development and desktop environment has one of these.
        let found = command_exists("sh") || command_exists("cmd") || command_exists("powershell");
        assert!(found);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unix_terminal_args_support_common_emulators() {
        let script = terminal_shell_script("/bin/zsh", Some("ping example.com"));
        assert!(script.contains("ping example.com"));
        assert!(script.contains("exec '/bin/zsh' -i"));
        let gnome = unix_terminal_args("gnome-terminal", "/bin/zsh", &script);
        assert_eq!(gnome[0], "--");
        assert_eq!(gnome[1], "/bin/zsh");
        let kitty = unix_terminal_args("kitty", "/bin/zsh", &script);
        assert_eq!(kitty[0], "/bin/zsh");
        let xterm = unix_terminal_args("xterm", "/bin/zsh", &script);
        assert_eq!(xterm[0], "-e");
        assert_eq!(xterm[1], "/bin/zsh");
    }

    #[cfg(unix)]
    #[test]
    fn unix_shell_prefers_configured_then_env_then_fallback() {
        let error = resolve_unix_shell("kestrel-no-such-shell-xyz")
            .expect_err("missing configured shell must fail");
        assert!(error.contains("not found"));
        let resolved = resolve_unix_shell("").expect("a fallback shell should exist");
        assert!(!resolved.is_empty());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn missing_configured_terminal_is_rejected() {
        let error = launch_in_terminal(Some("echo hi"), "kestrel-no-such-terminal-xyz", "")
            .expect_err("missing configured terminal must fail");
        assert!(error.contains("not found") || error.contains("No terminal"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_terminal_args_handle_common_terminals() {
        let cmd_args = windows_shell_args("cmd.exe", Some("ping example.com"));
        assert_eq!(
            cmd_args,
            vec!["/K".to_string(), "ping example.com".to_string()]
        );
        let wt = windows_terminal_args("wt.exe", "cmd.exe", &cmd_args);
        assert_eq!(wt[0], "new-tab");
        assert_eq!(wt[1], "cmd.exe");
        assert!(wt.contains(&"/K".to_string()));
        let powershell = windows_shell_args("powershell.exe", Some("ping example.com"));
        assert_eq!(powershell[0], "-NoExit");
    }
}
