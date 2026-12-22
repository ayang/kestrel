use std::process::Command;

use crate::model::SystemCommand;

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args);
    // System helpers must see the desktop session environment, not Kestrel's
    // rewritten GUI environment (for example Wayland lockers need
    // `WAYLAND_DISPLAY`).
    crate::platform::open::prepare_child_command(&mut command, None);
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{program} exited with {status}")),
        Err(error) => Err(format!("Could not run {program}: {error}")),
    }
}

/// Execute a built-in system command. All commands are explicit user actions and
/// use documented platform helpers.
pub fn execute(command: SystemCommand) -> Result<(), String> {
    match command {
        SystemCommand::LockScreen => lock_screen(),
        SystemCommand::Sleep => sleep(),
        SystemCommand::EmptyTrash => empty_trash(),
    }
}

fn lock_screen() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        run(
            "/System/Library/CoreServices/Menu Extras/User.menu/Contents/Resources/CGSession",
            &["-suspend"],
        )
    }
    #[cfg(windows)]
    {
        run("rundll32.exe", &["user32.dll,LockWorkStation"])
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if crate::platform::open::command_exists("loginctl")
            && run("loginctl", &["lock-session"]).is_ok()
        {
            return Ok(());
        }
        for (program, args) in [
            ("xdg-screensaver", vec!["lock"]),
            ("gnome-screensaver-command", vec!["-l"]),
            ("swaylock", vec![]),
        ] {
            if crate::platform::open::command_exists(program) && run(program, &args).is_ok() {
                return Ok(());
            }
        }
        Err("No supported screen-locking command was found".into())
    }
}

fn sleep() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        run("pmset", &["sleepnow"])
    }
    #[cfg(windows)]
    {
        run("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"])
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if crate::platform::open::command_exists("systemctl") {
            return run("systemctl", &["suspend"]);
        }
        Err("systemctl is required to suspend this system".into())
    }
}

fn empty_trash() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        run(
            "osascript",
            &["-e", "tell application \"Finder\" to empty trash"],
        )
    }
    #[cfg(windows)]
    {
        run(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "Clear-RecycleBin -Force -ErrorAction SilentlyContinue",
            ],
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if crate::platform::open::command_exists("gio") && run("gio", &["trash", "--empty"]).is_ok()
        {
            return Ok(());
        }
        // Fall back to the freedesktop trash directory in the home folder.
        let trash = crate::platform::paths::home_dir().join(".local/share/Trash");
        let files = trash.join("files");
        let info = trash.join("info");
        let mut removed_any = false;
        for dir in [files, info] {
            if let Ok(read_dir) = std::fs::read_dir(&dir) {
                for entry in read_dir.flatten() {
                    let path = entry.path();
                    let result = if path.is_dir() {
                        std::fs::remove_dir_all(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                    if result.is_ok() {
                        removed_any = true;
                    }
                }
            }
        }
        if removed_any {
            Ok(())
        } else {
            Err("The trash is already empty, or gio is not installed".into())
        }
    }
}
