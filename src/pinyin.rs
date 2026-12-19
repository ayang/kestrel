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
}
