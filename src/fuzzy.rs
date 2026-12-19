//! A small, allocation-light fuzzy subsequence matcher.
//!
//! Matches are scored with the familiar launcher heuristics: prefix and word
//! boundary matches score highly, consecutive characters get a bonus, and
//! scattered matches are penalised. Scoring is a single linear pass over the
//! haystack. Callers that score many haystacks should reuse a [`Scratch`]
//! buffer and prefilter with [`could_match_terms`] so rejected files cost only
//! a byte scan.

const MATCH_BASE: f32 = 1.0;
const START_BONUS: f32 = 4.0;
const BOUNDARY_BONUS: f32 = 3.2;
const CONSECUTIVE_BONUS: f32 = 2.4;
const GAP_PENALTY: f32 = 0.18;

fn is_boundary(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '/'
            | '\\'
            | '_'
            | '-'
            | '.'
            | ':'
            | '@'
            | ','
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '+'
    )
}

fn position_bonus(prev: Option<char>, at_start: bool) -> f32 {
    if at_start {
        START_BONUS
    } else if prev.is_some_and(is_boundary) {
        BOUNDARY_BONUS
    } else {
        0.0
    }
}

/// Reusable buffers for unicode scoring without allocating on every call.
#[derive(Default)]
pub struct Scratch {
    query_chars: Vec<char>,
    haystack_chars: Vec<char>,
}

impl Scratch {
    /// Score a query as a subsequence of `haystack`. Both inputs must already
    /// be lowercase, otherwise matching is case-sensitive.
    pub fn score_lower(&mut self, query: &str, haystack: &str) -> Option<f32> {
        if query.is_empty() {
            return Some(0.0);
        }
        if haystack.len() < query.len() {
            return None;
        }
        if query.is_ascii() && haystack.is_ascii() {
            score_ascii(query.as_bytes(), haystack.as_bytes())
        } else {
            self.query_chars.clear();
            self.query_chars.extend(query.chars());
            self.haystack_chars.clear();
            self.haystack_chars.extend(haystack.chars());
            let q = std::mem::take(&mut self.query_chars);
            let h = std::mem::take(&mut self.haystack_chars);
            let result = score_chars(&q, &h);
            self.query_chars = q;
            self.haystack_chars = h;
            result
        }
    }

    /// Word-order-insensitive matching: every whitespace-separated term must be
    /// a subsequence of the haystack.
    pub fn score_terms(&mut self, query_lower: &str, haystack_lower: &str) -> Option<f32> {
        let mut terms = query_lower.split_whitespace();
        let Some(first) = terms.next() else {
            return self.score_lower(query_lower, haystack_lower);
        };
        let Some(second) = terms.next() else {
            return self.score_lower(query_lower, haystack_lower);
        };
        let mut total =
            self.score_lower(first, haystack_lower)? + self.score_lower(second, haystack_lower)?;
        for term in terms {
            total += self.score_lower(term, haystack_lower)?;
        }
        // Prefer direct ordered matching when it is available.
        let direct = self.score_lower(query_lower, haystack_lower);
        Some(direct.map_or(total, |d| d.max(total)))
    }
}

/// Cheap necessary condition for [`score_terms`]: every query term must be a
/// subsequence of the haystack. Runs without allocation or scoring buffers.
pub fn could_match_terms(query_lower: &str, haystack_lower: &str) -> bool {
    let mut terms = query_lower.split_whitespace();
    let Some(first) = terms.next() else {
        return is_subsequence(query_lower, haystack_lower);
    };
    let Some(second) = terms.next() else {
        return is_subsequence(query_lower, haystack_lower);
    };
    if !is_subsequence(first, haystack_lower) || !is_subsequence(second, haystack_lower) {
        return false;
    }
    terms.all(|term| is_subsequence(term, haystack_lower))
}

fn is_subsequence(query: &str, haystack: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if haystack.len() < query.len() {
        return false;
    }
    if query.is_ascii() && haystack.is_ascii() {
        let q = query.as_bytes();
        let mut qi = 0;
        for &byte in haystack.as_bytes() {
            if byte == q[qi] {
                qi += 1;
                if qi == q.len() {
                    return true;
                }
            }
        }
        false
    } else {
        let mut chars = haystack.chars();
        'outer: for qc in query.chars() {
            for hc in chars.by_ref() {
                if hc == qc {
                    continue 'outer;
                }
            }
            return false;
        }
        true
    }
}

/// Score a query as a subsequence of `haystack`. Both inputs must already be
/// lowercase, otherwise matching is case-sensitive.
pub fn score_lower(query: &str, haystack: &str) -> Option<f32> {
    Scratch::default().score_lower(query, haystack)
}

/// Score a query against a haystack, lowercasing on the fly.
pub fn score(query: &str, haystack: &str) -> Option<f32> {
    let q = query.to_lowercase();
    let h = haystack.to_lowercase();
    score_lower(&q, &h)
}

fn score_ascii(q: &[u8], h: &[u8]) -> Option<f32> {
    let qlen = q.len();
    if qlen > h.len() {
        return None;
    }
    let mut qi = 0usize;
    let mut last: Option<usize> = None;
    let mut score = 0.0f32;
    for (j, &hc) in h.iter().enumerate() {
        if hc != q[qi] {
            continue;
        }
        let prev_ch = if j > 0 { Some(h[j - 1] as char) } else { None };
        if qi == 0 {
            score = MATCH_BASE + position_bonus(prev_ch, j == 0);
        } else {
            let mut add = MATCH_BASE
                + if prev_ch.is_some_and(is_boundary) {
                    BOUNDARY_BONUS
                } else {
                    0.0
                };
            if last == Some(j - 1) {
                add += CONSECUTIVE_BONUS;
            } else {
                let gap = last.map_or(0, |last| j - last - 1);
                add -= GAP_PENALTY * gap as f32;
            }
            score += add;
        }
        last = Some(j);
        qi += 1;
        if qi == qlen {
            return Some(score);
        }
    }
    None
}

fn score_chars(q: &[char], h: &[char]) -> Option<f32> {
    let qlen = q.len();
    if qlen > h.len() {
        return None;
    }
    let mut qi = 0usize;
    let mut last: Option<usize> = None;
    let mut score = 0.0f32;
    for (j, &hc) in h.iter().enumerate() {
        if hc != q[qi] {
            continue;
        }
        let prev_ch = if j > 0 { Some(h[j - 1]) } else { None };
        if qi == 0 {
            score = MATCH_BASE + position_bonus(prev_ch, j == 0);
        } else {
            let mut add = MATCH_BASE
                + if prev_ch.is_some_and(is_boundary) {
                    BOUNDARY_BONUS
                } else {
                    0.0
                };
            if last == Some(j - 1) {
                add += CONSECUTIVE_BONUS;
            } else {
                let gap = last.map_or(0, |last| j - last - 1);
                add -= GAP_PENALTY * gap as f32;
            }
            score += add;
        }
        last = Some(j);
        qi += 1;
        if qi == qlen {
            return Some(score);
        }
    }
    None
}

/// Word-order-insensitive matching: every whitespace-separated term must be a
/// subsequence of the haystack. Useful for queries like "chrome google" while
/// typing.
pub fn score_terms(query_lower: &str, haystack_lower: &str) -> Option<f32> {
    Scratch::default().score_terms(query_lower, haystack_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_prefix_win() {
        let prefix = score("ch", "chrome").unwrap();
        let scattered = score("ch", "cachyos helper").unwrap();
        assert!(prefix > scattered);
    }

    #[test]
    fn acronyms_match_word_boundaries() {
        assert!(score("gc", "google chrome").is_some());
        assert!(score("ps", "adobe photoshop").is_some());
        assert!(score("vsc", "visual studio code").is_some());
        let gc = score("gc", "google chrome").unwrap();
        let gc_other = score("gc", "logic").unwrap();
        assert!(
            gc > gc_other,
            "word-boundary acronym should beat mid-word match"
        );
    }

    #[test]
    fn no_match_returns_none() {
        assert!(score("xyz", "google chrome").is_none());
        assert!(score("google ", "google").is_none());
        assert_eq!(score("", "anything"), Some(0.0));
    }

    #[test]
    fn unicode_is_supported() {
        assert!(score("设", "系统设置").is_some());
        assert!(score("设置", "系统设置").is_some());
        assert!(score("café", "cafe").is_none());
        assert!(score("café", "café").is_some());
    }

    #[test]
    fn terms_can_be_reordered() {
        let ordered = score_terms("chrome google", "google chrome").is_some();
        assert!(ordered);
        assert!(score_terms("zzz google", "google chrome").is_none());
    }

    #[test]
    fn long_queries_do_not_panic() {
        let haystack = "a".repeat(500);
        assert!(score_lower("aaaaa", &haystack).is_some());
        assert!(score_lower("aaaaab", &haystack).is_none());
    }

    #[test]
    fn prefilter_agrees_with_scoring() {
        for (query, haystack) in [
            ("file", "file.txt"),
            ("xyz", "file.txt"),
            ("fi", "my file.txt"),
            ("zzz", "my file.txt"),
            ("", "file"),
            ("ff", "file"),
        ] {
            assert_eq!(
                could_match_terms(query, haystack),
                score_terms(query, haystack).is_some(),
                "query={query:?} haystack={haystack:?}"
            );
        }
        for (query, haystack) in [
            ("chrome google", "google chrome"),
            ("zzz google", "google chrome"),
        ] {
            assert_eq!(
                could_match_terms(query, haystack),
                score_terms(query, haystack).is_some(),
                "query={query:?} haystack={haystack:?}"
            );
        }
    }
}
