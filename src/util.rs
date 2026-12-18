use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch. Returns 0 if the clock is before the epoch.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

/// Turn an arbitrary display name into a filesystem-safe identifier.
pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "extension".to_string()
    } else {
        out
    }
}

/// Expand a leading `~` or `~/...` against the user's home directory.
pub fn expand_tilde(input: &str) -> PathBuf {
    if input == "~" {
        return crate::platform::paths::home_dir();
    }
    if let Some(rest) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))
    {
        return crate::platform::paths::home_dir().join(rest);
    }
    PathBuf::from(input)
}

/// A compact human readable age such as "just now", "4m", "3h" or "2d".
pub fn human_age(then_unix: u64) -> String {
    let now = now_unix();
    if then_unix == 0 || then_unix > now {
        return "just now".to_string();
    }
    let secs = now - then_unix;
    if secs < 10 {
        "just now".to_string()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

/// Truncate to a maximum number of characters, appending an ellipsis.
pub fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    let mut out: String = input.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Truncate a string to a byte budget without splitting UTF-8 code points.
pub fn truncate_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// Write a file atomically via a temporary sibling and rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            // Windows does not replace existing files with rename.
            let _ = std::fs::remove_file(path);
            std::fs::rename(&tmp, path).map_err(|_| first)
        }
    }
}

/// Trim a string on both ends and return it as an owned value.
pub fn trimmed(input: &str) -> String {
    input.trim().to_string()
}

/// Remove a leading UTF-8 BOM.
pub fn strip_bom(input: &str) -> &str {
    input.strip_prefix('\u{feff}').unwrap_or(input)
}

/// Format a byte size with binary units.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_stable_and_safe() {
        assert_eq!(slugify("Hello World!"), "hello-world");
        assert_eq!(slugify("  "), "extension");
        assert_eq!(
            slugify("com.example.My_Extension"),
            "com-example-my-extension"
        );
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd");
    }

    #[test]
    fn truncation_is_utf8_safe() {
        assert_eq!(truncate_bytes("héllo", 2), "h");
        assert_eq!(truncate_chars("héllo", 4), "hél…");
        assert_eq!(human_bytes(1536), "1.5 KiB");
    }
}
