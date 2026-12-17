//! Identity preparation for the Wayland GlobalShortcuts portal.
//!
//! Since xdg-desktop-portal 1.20, host applications must register a reverse-DNS
//! app ID through `org.freedesktop.host.portal.Registry` before asking for
//! portals that are scoped to an app. The registry resolves that ID through
//! `GDesktopAppInfo`, so `<app-id>.desktop` must be installed in an XDG data
//! directory. A portable Kestrel binary does not ship one, so this module
//! writes a hidden user-level alias when no copy exists.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::platform::apps::application_dirs;

const PORTAL_ENTRY_MARKER: &str = "X-Kestrel-Portal-Alias=true";

fn quote_exec_path(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| "the Kestrel executable path is not valid UTF-8".to_string())?;
    if text.chars().any(|character| character.is_control()) {
        return Err("the Kestrel executable path contains control characters".into());
    }
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '\\' | '"' | '`' | '$' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    Ok(quoted)
}

fn desktop_entry_text(executable: &Path) -> Result<String, String> {
    let exec = quote_exec_path(executable)?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Kestrel\n\
         Exec={exec}\n\
         Icon={}\n\
         NoDisplay=true\n\
         {PORTAL_ENTRY_MARKER}\n",
        crate::APP_ID
    ))
}

fn is_our_entry(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|text| text.lines().any(|line| line.trim() == PORTAL_ENTRY_MARKER))
        .unwrap_or(false)
}

fn write_bytes_atomically(path: &Path, content: &[u8]) -> Result<(), String> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "invalid desktop entry path".to_string())?;
    let temporary = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    if let Err(error) = fs::write(&temporary, content) {
        let _ = fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(())
}

fn write_atomically(path: &Path, content: &str) -> Result<(), String> {
    write_bytes_atomically(path, content.as_bytes())
}

fn user_data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::platform::paths::home_dir().join(".local/share"))
}

fn ensure_portal_icon() -> Result<(), String> {
    let icon_path = user_data_home()
        .join("icons/hicolor/256x256/apps")
        .join(format!("{}.png", crate::APP_ID));
    let icon = crate::icons::app_icon();
    let image = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba)
        .ok_or_else(|| "the application icon has an invalid size".to_string())?;
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|error| format!("could not encode the application icon: {error}"))?;
    let png = png.into_inner();
    if icon_path.is_file()
        && fs::read(&icon_path)
            .map(|existing| existing == png)
            .unwrap_or(false)
    {
        return Ok(());
    }
    if let Some(directory) = icon_path.parent() {
        fs::create_dir_all(directory)
            .map_err(|error| format!("could not create {} ({error})", directory.display()))?;
    }
    write_bytes_atomically(&icon_path, &png)
        .map_err(|error| format!("could not write {} ({error})", icon_path.display()))
}

/// Whether Kestrel is running inside Flatpak, Snap or a similar host-app
/// sandbox. The portal already knows the app ID for sandboxed applications, so
/// host registration and the hidden desktop alias must be skipped.
pub fn running_in_sandbox() -> bool {
    Path::new("/.flatpak-info").exists()
        || std::env::var_os("FLATPAK_ID").is_some()
        || std::env::var_os("SNAP").is_some()
}

/// Ensure a `<APP_ID>.desktop` entry exists in the user's XDG application
/// directory when no system entry provides one. An existing entry that was not
/// written by Kestrel is left untouched.
pub fn ensure_portal_desktop_entry() -> Result<(), String> {
    if running_in_sandbox() {
        return Ok(());
    }
    let filename = format!("{}.desktop", crate::APP_ID);
    let dirs = application_dirs();
    let Some(user_applications) = dirs.first() else {
        return Err("no XDG application directory is available".into());
    };
    let user_entry = user_applications.join(&filename);

    if dirs
        .iter()
        .skip(1)
        .any(|directory| directory.join(&filename).is_file())
    {
        if is_our_entry(&user_entry) {
            let _ = fs::remove_file(&user_entry);
        }
        return Ok(());
    }

    if user_entry.is_file() && !is_our_entry(&user_entry) {
        // Respect a desktop entry installed or authored by the user. If it is
        // invalid the portal registration error will explain the problem.
        return Ok(());
    }

    let executable = std::env::current_exe()
        .map_err(|error| format!("could not determine the Kestrel executable path: {error}"))?;
    let content = desktop_entry_text(&executable)?;
    let content_matches = user_entry.is_file()
        && fs::read_to_string(&user_entry)
            .map(|existing| existing == content)
            .unwrap_or(false);
    if !content_matches {
        fs::create_dir_all(user_applications).map_err(|error| {
            format!("could not create {} ({error})", user_applications.display())
        })?;
        write_atomically(&user_entry, &content)
            .map_err(|error| format!("could not write {} ({error})", user_entry.display()))?;
    }
    if let Err(error) = ensure_portal_icon() {
        eprintln!("kestrel: could not install the Wayland application icon: {error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_exec_quoting_and_marker_are_stable() {
        let entry = desktop_entry_text(Path::new("/home/a b/kestrel")).unwrap();
        assert!(entry.contains("Name=Kestrel\n"));
        assert!(entry.contains("Exec=\"/home/a b/kestrel\"\n"));
        assert!(entry.contains(&format!("Icon={}\n", crate::APP_ID)));
        assert!(entry.contains("NoDisplay=true\n"));
        assert!(entry.contains(&format!("{PORTAL_ENTRY_MARKER}\n")));
        assert!(entry.starts_with("[Desktop Entry]\n"));
    }

    #[test]
    fn desktop_exec_special_characters_are_escaped() {
        let quoted = quote_exec_path(Path::new("/tmp/$x`y\"z\\q%p")).unwrap();
        assert_eq!(quoted, "\"/tmp/\\$x\\`y\\\"z\\\\q%%p\"");
    }
}
