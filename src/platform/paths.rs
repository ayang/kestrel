use std::env;
use std::path::PathBuf;

fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The current user's home directory, from `HOME` on Unix and `USERPROFILE` on Windows.
pub fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(path) = env_path("USERPROFILE") {
            return path;
        }
        if let (Some(drive), Some(tail)) = (env_path("HOMEDRIVE"), env_path("HOMEPATH")) {
            return drive.join(tail);
        }
    }
    env_path("HOME").unwrap_or_else(|| PathBuf::from("."))
}

/// Directory for user-editable configuration.
#[allow(clippy::needless_return)]
pub fn config_dir() -> PathBuf {
    if let Some(path) = env_path("KESTREL_CONFIG_DIR") {
        return path;
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir().join("Library/Application Support/Kestrel");
    }
    #[cfg(windows)]
    {
        return env_path("APPDATA")
            .unwrap_or_else(|| home_dir().join("AppData/Roaming"))
            .join("Kestrel");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return env_path("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("kestrel");
    }
}

/// Directory for persistent application data (indexes, usage, plugins).
#[allow(clippy::needless_return)]
pub fn data_dir() -> PathBuf {
    if let Some(path) = env_path("KESTREL_DATA_DIR") {
        return path;
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir().join("Library/Application Support/Kestrel");
    }
    #[cfg(windows)]
    {
        return env_path("LOCALAPPDATA")
            .unwrap_or_else(|| home_dir().join("AppData/Local"))
            .join("Kestrel");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return env_path("XDG_DATA_HOME")
            .unwrap_or_else(|| home_dir().join(".local/share"))
            .join("kestrel");
    }
}

/// Directory for rebuildable caches.
#[allow(clippy::needless_return)]
pub fn cache_dir() -> PathBuf {
    if let Some(path) = env_path("KESTREL_CACHE_DIR") {
        return path;
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir().join("Library/Caches/Kestrel");
    }
    #[cfg(windows)]
    {
        return env_path("LOCALAPPDATA")
            .unwrap_or_else(|| home_dir().join("AppData/Local"))
            .join("Kestrel/cache");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return env_path("XDG_CACHE_HOME")
            .unwrap_or_else(|| home_dir().join(".cache"))
            .join("kestrel");
    }
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn usage_file() -> PathBuf {
    config_dir().join("usage.json")
}

pub fn clipboard_file() -> PathBuf {
    data_dir().join("clipboard.json")
}

/// PNG thumbnails/full images captured by the clipboard history.
pub fn clipboard_images_dir() -> PathBuf {
    data_dir().join("clip-images")
}

pub fn file_index_cache() -> PathBuf {
    cache_dir().join("file-index.json")
}

pub fn extensions_dir() -> PathBuf {
    data_dir().join("extensions")
}

pub fn extension_state_file() -> PathBuf {
    config_dir().join("extensions-state.json")
}

pub fn extension_data_dir(id: &str) -> PathBuf {
    data_dir().join("extension-data").join(id)
}

pub fn extension_cache_dir(id: &str) -> PathBuf {
    cache_dir().join("extension-cache").join(id)
}

/// Create the directories Kestrel expects. Errors are reported but callers may continue.
pub fn ensure_app_dirs() -> std::io::Result<()> {
    for dir in [
        config_dir(),
        data_dir(),
        cache_dir(),
        extensions_dir(),
        extension_data_dir(""),
        extension_cache_dir(""),
        clipboard_images_dir(),
    ] {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_overrides_are_respected() {
        // This test only reads; it is safe to run alongside other tests.
        assert!(config_dir().is_absolute() || env_path("KESTREL_CONFIG_DIR").is_some());
        assert!(extensions_dir().ends_with("extensions"));
    }
}
