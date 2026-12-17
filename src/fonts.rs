//! System font discovery.
//!
//! egui ships with good Latin fonts, but a launcher must render app names, file
//! names and queries in Chinese, Japanese and Korean. We load a system CJK font
//! (and, when available, clearer UI weights) at startup while keeping egui's
//! defaults as fallbacks.

use eframe::egui::{self, FontDefinitions, FontFamily};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
struct Loaded {
    regular: Option<String>,
    semibold: Option<String>,
    cjk: Option<String>,
    mono: Option<String>,
}

fn candidates(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

fn regular_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        candidates(&[
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
        ])
    } else if cfg!(windows) {
        candidates(&["C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/arial.ttf"])
    } else {
        candidates(&[
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/cantarell/Cantarell-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ])
    }
}

fn semibold_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        candidates(&[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ])
    } else if cfg!(windows) {
        candidates(&[
            "C:/Windows/Fonts/segoeuib.ttf",
            "C:/Windows/Fonts/arialbd.ttf",
        ])
    } else {
        candidates(&[
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/cantarell/Cantarell-Bold.ttf",
        ])
    }
}

fn cjk_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        candidates(&[
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ])
    } else if cfg!(windows) {
        candidates(&[
            "C:/Windows/Fonts/msyh.ttc",
            "C:/Windows/Fonts/msyh.ttf",
            "C:/Windows/Fonts/simhei.ttf",
            "C:/Windows/Fonts/simsun.ttc",
        ])
    } else {
        candidates(&[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJKsc-Regular.otf",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Medium.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/arphic/uming.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ])
    }
}

fn mono_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        candidates(&[
            "/System/Library/Fonts/SFMono-Regular.otf",
            "/System/Library/Fonts/Menlo.ttc",
        ])
    } else if cfg!(windows) {
        candidates(&["C:/Windows/Fonts/consola.ttf", "C:/Windows/Fonts/cour.ttf"])
    } else {
        candidates(&[
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
        ])
    }
}

fn load_first(
    candidates: &[PathBuf],
    fonts: &mut FontDefinitions,
    key: &str,
    index: u32,
) -> Option<String> {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut data = egui::FontData::from_owned(bytes);
            data.index = index;
            fonts.font_data.insert(key.to_string(), Arc::new(data));
            return Some(key.to_string());
        }
    }
    None
}

fn dedupe(names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

/// Discover and install system fonts. Must be called once before rendering.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts.families.clone();
    let default_prop = defaults
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = defaults
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let regular = load_first(&regular_candidates(), &mut fonts, "kestrel_ui_regular", 0);
    let semibold = load_first(&semibold_candidates(), &mut fonts, "kestrel_ui_bold", 0);
    let cjk = load_first(&cjk_candidates(), &mut fonts, "kestrel_cjk", 0);
    let mono = load_first(&mono_candidates(), &mut fonts, "kestrel_mono", 0);
    let loaded = Loaded {
        regular,
        semibold,
        cjk,
        mono,
    };

    // Proportional family: custom regular, CJK fallback, then egui defaults.
    let mut proportional = Vec::new();
    if let Some(name) = &loaded.regular {
        proportional.push(name.clone());
    }
    if let Some(name) = &loaded.cjk {
        proportional.push(name.clone());
    }
    proportional.extend(default_prop.clone());
    fonts
        .families
        .insert(FontFamily::Proportional, dedupe(proportional));

    // Semibold family for titles. Fall back to the regular face if no bold
    // system face exists.
    let mut semibold = Vec::new();
    if let Some(name) = loaded.semibold.as_ref().or(loaded.regular.as_ref()) {
        semibold.push(name.clone());
    }
    if let Some(name) = &loaded.cjk {
        semibold.push(name.clone());
    }
    semibold.extend(default_prop.clone());
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), dedupe(semibold));

    let mut monospace = Vec::new();
    if let Some(name) = &loaded.mono {
        monospace.push(name.clone());
    }
    if let Some(name) = &loaded.cjk {
        monospace.push(name.clone());
    }
    monospace.extend(default_mono);
    fonts
        .families
        .insert(FontFamily::Monospace, dedupe(monospace));

    ctx.set_fonts(fonts);
}
