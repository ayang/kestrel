//! Launch Kestrel automatically when the user signs in.

use std::path::PathBuf;
#[cfg(windows)]
use std::process::Command;

#[cfg(not(windows))]
use crate::platform::paths;
#[cfg(not(windows))]
use std::path::Path;

#[cfg(windows)]
const WINDOWS_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const WINDOWS_VALUE: &str = "Kestrel";
#[cfg(target_os = "macos")]
const MACOS_LABEL: &str = "dev.kestrel.Kestrel";

fn current_exe() -> Result<PathBuf, String> {
    std::env::current_exe()
        .map_err(|error| format!("Could not locate the Kestrel executable: {error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn desktop_entry_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::home_dir().join(".config"));
    base.join("autostart").join("kestrel.desktop")
}

pub fn enabled() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("reg");
        command
            .args(["query", WINDOWS_RUN_KEY, "/v", WINDOWS_VALUE])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command.creation_flags(0x0800_0000);
        return command.status().is_ok_and(|status| status.success());
    }
    #[cfg(target_os = "macos")]
    {
        return launch_agent_path().is_file();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return desktop_entry_path().is_file();
    }
    #[allow(unreachable_code)]
    false
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let exe = current_exe()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("reg");
        if enabled {
            let value = format!("\"{}\" --show", exe.display());
            command.args([
                "add",
                WINDOWS_RUN_KEY,
                "/v",
                WINDOWS_VALUE,
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ]);
        } else {
            command.args(["delete", WINDOWS_RUN_KEY, "/v", WINDOWS_VALUE, "/f"]);
        }
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command.creation_flags(0x0800_0000);
        let status = command
            .status()
            .map_err(|error| format!("Could not update the startup entry: {error}"))?;
        if status.success() || (!enabled && !status.success()) {
            return Ok(());
        }
        return Err("Could not update the Windows startup entry".into());
    }
    #[cfg(target_os = "macos")]
    {
        let path = launch_agent_path();
        if enabled {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Could not create LaunchAgents folder: {error}"))?;
            }
            let plist = launch_agent_plist(&exe);
            std::fs::write(&path, plist)
                .map_err(|error| format!("Could not write the login item: {error}"))?;
        } else {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Could not remove the login item: {error}")),
            }
        }
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let path = desktop_entry_path();
        if enabled {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Could not create autostart folder: {error}"))?;
            }
            let entry = linux_desktop_entry(&exe);
            std::fs::write(&path, entry)
                .map_err(|error| format!("Could not write autostart entry: {error}"))?;
        } else {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Could not remove autostart entry: {error}")),
            }
        }
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Autostart is not supported on this platform".into())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_desktop_entry(exe: &Path) -> String {
    // Desktop entry Exec uses quoting rules similar to shell words.
    let quoted = exe
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Kestrel\n\
         Comment=Local-first keyboard launcher\n\
         Exec=\"{quoted}\" --show\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(target_os = "macos")]
fn launch_agent_path() -> PathBuf {
    paths::home_dir()
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{MACOS_LABEL}.plist"))
}

#[cfg(target_os = "macos")]
fn launch_agent_plist(exe: &Path) -> String {
    let exe = xml_escape(&exe.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key><string>{MACOS_LABEL}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{exe}</string>\n\
             <string>--show</string>\n\
           </array>\n\
           <key>RunAtLoad</key><true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

#[cfg(target_os = "macos")]
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn desktop_entry_quotes_the_executable() {
        let entry = super::linux_desktop_entry(std::path::Path::new("/opt/Kestrel/kestrel"));
        assert!(entry.contains("Exec=\"/opt/Kestrel/kestrel\" --show"));
        assert!(entry.contains("[Desktop Entry]"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn plist_contains_program_arguments() {
        let plist = super::launch_agent_plist(std::path::Path::new("/Applications/Kestrel"));
        assert!(plist.contains("<string>/Applications/Kestrel</string>"));
        assert!(plist.contains("<string>--show</string>"));
        assert!(plist.contains("dev.kestrel.Kestrel"));
    }
}
