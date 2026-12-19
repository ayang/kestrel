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
        let status = Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return match status {
            Ok(status) if status.success() => Ok(()),
            _ => open_path(path.parent().unwrap_or(path)),
        };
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
        return match spawned {
            Ok(_) => Ok(()),
            Err(_) => open_path(path),
        };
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

/// The platform shell used for user-entered commands and imported scripts.
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        "cmd".to_string()
    }
    #[cfg(not(windows))]
    {
        "sh".to_string()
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
}
