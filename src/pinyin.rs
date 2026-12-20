//! Pinyin initial-letter folding for Chinese names.
//!
//! Chinese application and file names are indexed with their ASCII pinyin
//! initials (for example `微信` → `wx`) so a keyboard-focused launcher can find
//! them without switching input methods. ASCII characters are kept as-is and
//! punctuation becomes a space so fuzzy word-boundary bonuses still apply.

use pinyin::ToPinyin;

/// Return a lowercase ASCII string containing the original ASCII letters and
/// digits plus the first pinyin letter of every Chinese character.
pub fn initials_lower(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = true;
    for ch in text.chars() {
        if ch.is_ascii() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
                last_space = false;
            } else if !last_space {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        if let Some(pinyin) = ch.to_pinyin() {
            if let Some(initial) = pinyin.plain().chars().next() {
                out.push(initial.to_ascii_lowercase());
                last_space = false;
                continue;
            }
        }
        // Non-Han symbols and punctuation separate words.
        if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn flush_pinyin_run(out: &mut String, initials: &mut String, full: &mut String) {
    if initials.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(initials);
    if !full.is_empty() {
        out.push(' ');
        out.push_str(full);
    }
    initials.clear();
    full.clear();
}

/// Return ASCII search tokens for every run of Han characters: both the pinyin
/// initials (`微信` → `wx`) and the full pinyin (`weixin`). ASCII text is
/// ignored because names, aliases and keywords are scored separately.
pub fn search_terms_lower(text: &str) -> String {
    let mut out = String::new();
    let mut initials = String::new();
    let mut full = String::new();
    for ch in text.chars() {
        if let Some(pinyin) = ch.to_pinyin() {
            let plain = pinyin.plain();
            if let Some(initial) = plain.chars().next() {
                initials.push(initial.to_ascii_lowercase());
            }
            for syllable in plain.chars() {
                full.push(syllable.to_ascii_lowercase());
            }
        } else {
            flush_pinyin_run(&mut out, &mut initials, &mut full);
        }
    }
    flush_pinyin_run(&mut out, &mut initials, &mut full);
    out
}

/// Whether `text` contains at least one character that folds to a pinyin
/// initial. Callers use this to avoid an extra fuzzy pass for pure-ASCII names.
pub fn has_pinyin(text: &str) -> bool {
    text.chars().any(|ch| ch.to_pinyin().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_chinese_initials_and_keeps_ascii() {
        assert_eq!(initials_lower("微信"), "wx");
        assert_eq!(initials_lower("腾讯会议"), "txhy");
        assert_eq!(initials_lower("WeChat 微信"), "wechat wx");
        assert_eq!(initials_lower("Visual Studio Code"), "visual studio code");
        assert_eq!(initials_lower("网易云音乐"), "wyyyl");
    }

    #[test]
    fn detects_pinyin_capability() {
        assert!(has_pinyin("微信"));
        assert!(has_pinyin("WeChat 微信"));
        assert!(!has_pinyin("Google Chrome"));
    }

    #[test]
    fn search_terms_include_initials_and_full_pinyin() {
        assert_eq!(search_terms_lower("微信"), "wx weixin");
        assert_eq!(search_terms_lower("WeChat 微信"), "wx weixin");
        let terms = search_terms_lower("腾讯会议");
        assert!(terms.contains("txhy"), "{terms}");
        assert!(terms.contains("tengxunhuiyi"), "{terms}");
        assert_eq!(search_terms_lower("Google Chrome"), "");
    }
}
