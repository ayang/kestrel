use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// Upper bound on remembered environment variables (Kestrel only records a
/// handful of GUI-session variables).
const MAX_PRESERVED_CHILD_ENV: usize = 32;

/// Variables that describe Kestrel's own session (set by Kestrel for its GUI
/// backend, or by the desktop that launched Kestrel) and must never be handed
/// to child processes.
const KESTREL_INTERNAL_ENV: &[&str] = &[
    "KESTREL_WAYLAND_SESSION",
    "KESTREL_XWAYLAND_WINDOW",
    "GIO_LAUNCHED_DESKTOP_FILE",
    "GIO_LAUNCHED_DESKTOP_FILE_PID",
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
];

type PreservedEnv = Vec<(OsString, Option<OsString>)>;

static PRESERVED_CHILD_ENV: OnceLock<Mutex<PreservedEnv>> = OnceLock::new();

fn preserved_child_env() -> std::sync::MutexGuard<'static, PreservedEnv> {
    PRESERVED_CHILD_ENV
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Remember the current value of an environment variable Kestrel is about to
/// change for its own process (for example `WAYLAND_DISPLAY` when the window
/// runs under XWayland). Children spawned later receive the remembered value
/// instead of Kestrel's modified one. The first recorded value wins, so a
/// later call can never replace the desktop session's value with a modified
/// one.
pub fn preserve_environment_for_children(key: &str) {
    if key.is_empty() {
        return;
    }
    let mut preserved = preserved_child_env();
    if preserved.len() >= MAX_PRESERVED_CHILD_ENV
        || preserved
            .iter()
            .any(|(existing, _)| existing.as_os_str() == OsStr::new(key))
    {
        return;
    }
    preserved.push((OsString::from(key), std::env::var_os(key)));
}

/// When the desktop session is Wayland but Kestrel's own environment has no
/// `WAYLAND_DISPLAY` (for example Kestrel was started from a terminal that
/// inherited an environment stripped by an older Kestrel build), recover the
/// compositor socket from `$XDG_RUNTIME_DIR`. Wayland-first applications such
/// as WebKitGTK/Tauri apps crash when they fall back to X11 while EGL still
/// expects Wayland.
#[cfg(all(unix, not(target_os = "macos")))]
fn find_wayland_display_in(runtime: &Path, session_is_wayland: bool) -> Option<OsString> {
    use std::os::unix::fs::FileTypeExt;

    if !session_is_wayland {
        return None;
    }
    let mut candidates: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(runtime).ok()?.take(256).flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("wayland-") || name.ends_with(".lock") {
            continue;
        }
        if entry
            .file_type()
            .map(|kind| kind.is_socket())
            .unwrap_or(false)
        {
            candidates.push(name.to_string());
        }
    }
    candidates.sort();
    candidates.into_iter().next().map(OsString::from)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn recover_wayland_display() -> Option<OsString> {
    let session_wayland = std::env::var("XDG_SESSION_TYPE")
        .map(|value| value.trim().eq_ignore_ascii_case("wayland"))
        .unwrap_or(false);
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    if runtime.is_empty() {
        return None;
    }
    find_wayland_display_in(Path::new(&runtime), session_wayland)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn recover_wayland_display() -> Option<OsString> {
    None
}

/// Configure a child process so it starts like an application launched by the
/// desktop itself: with the environment the session gave Kestrel (before
/// Kestrel rewrote GUI variables for its own window), without Kestrel's
/// internal markers, and in a predictable working directory instead of
/// Kestrel's own directory.
pub fn prepare_child_command(command: &mut Command, cwd: Option<&Path>) {
    let child_wayland_display = {
        let preserved = preserved_child_env();
        for (key, value) in preserved.iter() {
            match value {
                Some(value) => {
                    command.env(key, value);
                }
                None => {
                    command.env_remove(key);
                }
            }
        }
        match preserved
            .iter()
            .find(|(key, _)| key.as_os_str() == OsStr::new("WAYLAND_DISPLAY"))
        {
            Some((_, Some(value))) => Some(value.clone()),
            Some((_, None)) => None,
            None => std::env::var_os("WAYLAND_DISPLAY").filter(|value| !value.is_empty()),
        }
    };
    if child_wayland_display.is_none() {
        if let Some(display) = recover_wayland_display() {
            command.env("WAYLAND_DISPLAY", display);
        }
    }
    for key in KESTREL_INTERNAL_ENV {
        command.env_remove(key);
    }
    let directory = match cwd {
        Some(directory) => Some(directory.to_path_buf()),
        None => {
            let home = crate::platform::paths::home_dir();
            home.is_dir().then_some(home)
        }
    };
    if let Some(directory) = directory {
        #[cfg(unix)]
        {
            if directory.is_absolute() {
                command.env("PWD", directory.as_os_str());
            } else {
                // An inherited `PWD` would point at Kestrel's directory.
                command.env_remove("PWD");
            }
        }
        command.current_dir(&directory);
    }
}

/// Wait for an `open`-style launcher to either finish or keep running. A
/// launcher still running after the timeout is considered successful and is
/// reaped in the background; an early nonzero exit lets the caller try the
/// next candidate, matching the `open` crate's detached semantics.
#[cfg(all(unix, not(target_os = "macos")))]
fn wait_for_launcher(child: &mut Child, timeout: std::time::Duration) -> std::io::Result<bool> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                return if status.success() {
                    Ok(true)
                } else {
                    Err(std::io::Error::other(format!(
                        "launcher exited with {status}"
                    )))
                };
            }
            None => {
                let now = std::time::Instant::now();
                if now >= deadline {
                    return Ok(false);
                }
                std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(10)));
            }
        }
    }
}

/// Reap a detached child in the background so long-running launchers do not
/// accumulate as zombies and the UI thread never blocks on them.
fn reap_in_background(mut child: Child) {
    let _ = std::thread::Builder::new()
        .name("kestrel-child-reaper".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let _ = child.wait();
        });
}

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
    open_detached(path.as_os_str())
        .map_err(|error| format!("Could not open {}: {error}", path.display()))
}

pub fn open_url(url: &str) -> Result<(), String> {
    open_detached(OsStr::new(url)).map_err(|error| format!("Could not open URL: {error}"))
}

fn open_detached(target: &OsStr) -> Result<(), String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        open_detached_linux(target)
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        open::that_detached(target).map_err(|error| error.to_string())
    }
}

/// Open a target through the desktop launchers with the sanitized child
/// environment. `open::that_detached` cannot configure the launcher's
/// environment, so the same launcher list from the `open` crate is spawned
/// here instead.
#[cfg(all(unix, not(target_os = "macos")))]
fn open_detached_linux(target: &OsStr) -> Result<(), String> {
    const LAUNCHER_FAILURE_CHECK_TIMEOUT: std::time::Duration =
        std::time::Duration::from_millis(250);
    let mut first_error: Option<String> = None;
    for mut command in open::commands(target) {
        prepare_child_command(&mut command, None);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let outcome = match command.spawn() {
            Ok(mut child) => match wait_for_launcher(&mut child, LAUNCHER_FAILURE_CHECK_TIMEOUT) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    reap_in_background(child);
                    Ok(())
                }
                Err(error) => Err(error.to_string()),
            },
            Err(error) => Err(error.to_string()),
        };
        match outcome {
            Ok(()) => return Ok(()),
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    Err(first_error.unwrap_or_else(|| "no application launcher is available".to_string()))
}

/// Reveal a file in the platform file manager, falling back to opening its
/// parent folder when selection support is unavailable.
pub fn reveal_path(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        command
            .arg("-R")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        prepare_child_command(&mut command, None);
        let status = command.status();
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
        let mut command = Command::new("explorer.exe");
        command
            .arg(format!("/select,{}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        prepare_child_command(&mut command, None);
        match command.spawn() {
            Ok(child) => {
                reap_in_background(child);
                Ok(())
            }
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
                let mut command = Command::new(program);
                command
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                prepare_child_command(&mut command, None);
                if let Ok(child) = command.spawn() {
                    reap_in_background(child);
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
        let mut command = Command::new("rundll32.exe");
        command
            .arg("shell32.dll,OpenAs_RunDLL")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        prepare_child_command(&mut command, None);
        match command.spawn() {
            Ok(child) => {
                reap_in_background(child);
                Ok(())
            }
            Err(_) => open_path(path),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let script = "on run argv\nset f to POSIX file (item 1 of argv)\ntell application \"Finder\" to open f using (choose application)\nend run";
        let mut command = Command::new("osascript");
        command
            .arg("-e")
            .arg(script)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        prepare_child_command(&mut command, None);
        match command.spawn() {
            Ok(child) => {
                reap_in_background(child);
                Ok(())
            }
            Err(_) => open_path(path),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if command_exists("mimeopen") {
            let mut command = Command::new("mimeopen");
            command
                .args(["-a", "--"])
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            prepare_child_command(&mut command, None);
            if let Ok(child) = command.spawn() {
                reap_in_background(child);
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
    prepare_child_command(&mut command, cwd);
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
    match command.spawn() {
        Ok(child) => {
            reap_in_background(child);
            Ok(())
        }
        Err(error) => Err(format!("Could not launch {program}: {error}")),
    }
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
    let mut terminal = Command::new(&program);
    terminal
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    prepare_child_command(&mut terminal, None);
    match terminal.spawn() {
        Ok(child) => {
            reap_in_background(child);
            Ok(())
        }
        Err(error) => Err(format!("Could not open terminal `{program}`: {error}")),
    }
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
    let mut terminal = Command::new("osascript");
    terminal
        .arg("-e")
        .arg(applescript)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    prepare_child_command(&mut terminal, None);
    match terminal.spawn() {
        Ok(child) => {
            reap_in_background(child);
            Ok(())
        }
        Err(error) => Err(format!("Could not open terminal: {error}")),
    }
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
    let mut terminal_command = Command::new(&program);
    terminal_command
        .args(&args)
        .creation_flags(CREATE_NEW_CONSOLE);
    prepare_child_command(&mut terminal_command, None);
    match terminal_command.spawn() {
        Ok(child) => {
            reap_in_background(child);
            Ok(())
        }
        Err(error) => Err(format!("Could not open terminal `{program}`: {error}")),
    }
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

    #[cfg(unix)]
    #[test]
    fn child_environment_restores_preserved_value() {
        let key = format!("KESTREL_TEST_PRESERVED_ENV_{}", std::process::id());
        std::env::set_var(&key, "session-value");
        preserve_environment_for_children(&key);
        std::env::set_var(&key, "kestrel-modified");

        let mut command = Command::new("sh");
        command.arg("-c").arg(format!("printf '%s' \"${{{key}}}\""));
        prepare_child_command(&mut command, None);
        let output = command.output().expect("sh should run");
        std::env::remove_var(&key);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "session-value");
    }

    #[cfg(unix)]
    #[test]
    fn child_environment_drops_kestrel_session_markers() {
        std::env::set_var("KESTREL_XWAYLAND_WINDOW", "1");
        std::env::set_var("GIO_LAUNCHED_DESKTOP_FILE", "kestrel.desktop");
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("printf '%s|%s' \"$KESTREL_XWAYLAND_WINDOW\" \"$GIO_LAUNCHED_DESKTOP_FILE\"");
        prepare_child_command(&mut command, None);
        let output = command.output().expect("sh should run");
        std::env::remove_var("KESTREL_XWAYLAND_WINDOW");
        std::env::remove_var("GIO_LAUNCHED_DESKTOP_FILE");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "|");
    }

    #[cfg(unix)]
    #[test]
    fn child_working_directory_prefers_explicit_directory() {
        let dir = std::env::temp_dir().join(format!("kestrel-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let expected = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        let mut command = Command::new("sh");
        command.arg("-c").arg("pwd -P");
        prepare_child_command(&mut command, Some(&dir));
        let output = command.output().expect("sh should run");
        let _ = std::fs::remove_dir_all(&dir);
        let actual = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        assert_eq!(actual, expected);
    }

    #[cfg(unix)]
    #[test]
    fn child_working_directory_defaults_to_home() {
        let home = crate::platform::paths::home_dir();
        if !home.is_dir() {
            return;
        }
        let expected = std::fs::canonicalize(&home).unwrap_or_else(|_| home.clone());
        let mut command = Command::new("sh");
        command.arg("-c").arg("pwd -P");
        prepare_child_command(&mut command, None);
        let output = command.output().expect("sh should run");
        let actual = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        assert_eq!(actual, expected);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn wayland_display_is_recovered_from_runtime_socket() {
        let dir = std::env::temp_dir().join(format!("kestrel-wayland-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let listener =
            std::os::unix::net::UnixListener::bind(dir.join("wayland-test0")).expect("bind socket");
        let _ = std::fs::write(dir.join("wayland-test0.lock"), b"");
        let _ = std::fs::write(dir.join("not-a-socket"), b"");

        assert_eq!(
            find_wayland_display_in(&dir, true),
            Some(OsString::from("wayland-test0"))
        );
        assert_eq!(find_wayland_display_in(&dir, false), None);

        drop(listener);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn launch_child_gets_preserved_environment_and_no_session_markers() {
        let key = format!("KESTREL_TEST_LAUNCH_ENV_{}", std::process::id());
        std::env::set_var(&key, "session-value");
        preserve_environment_for_children(&key);
        std::env::set_var(&key, "kestrel-modified");
        let output_file =
            std::env::temp_dir().join(format!("kestrel-launch-env-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&output_file);
        let script = format!(
            "printf '%s|%s' \"${{{key}}}\" \"${{KESTREL_XWAYLAND_WINDOW}}\" > '{}'",
            output_file.display()
        );
        std::env::set_var("KESTREL_XWAYLAND_WINDOW", "1");
        let launched = launch("sh", &["-c".to_string(), script], None);
        std::env::remove_var("KESTREL_XWAYLAND_WINDOW");
        std::env::remove_var(&key);
        launched.expect("launch sh");
        let mut content = String::new();
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&output_file) {
                if !text.is_empty() {
                    content = text;
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = std::fs::remove_file(&output_file);
        assert_eq!(content, "session-value|");
    }
}
