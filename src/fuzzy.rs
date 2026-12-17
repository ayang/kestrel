//! A small, allocation-light fuzzy subsequence matcher.
//!
//! Matches are scored with the familiar launcher heuristics: prefix and word
//! boundary matches score highly, consecutive characters get a bonus, and
//! scattered matches are penalised. The matcher operates on pre-lowercased
//! haystacks and uses an O(query * haystack) dynamic program, which keeps
//! interactive search well under a millisecond for typical app and file names.

const MATCH_BASE: f32 = 1.0;
const START_BONUS: f32 = 4.0;
const BOUNDARY_BONUS: f32 = 3.2;
const CONSECUTIVE_BONUS: f32 = 2.4;
const GAP_PENALTY: f32 = 0.18;
const NEG_INF: f32 = -1.0e30;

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

/// Score a query as a subsequence of `haystack`. Both inputs must already be
/// lowercase, otherwise matching is case-sensitive.
pub fn score_lower(query: &str, haystack: &str) -> Option<f32> {
    if query.is_empty() {
        return Some(0.0);
    }
    if haystack.len() < query.len() {
        return None;
    }
    if query.is_ascii() && haystack.is_ascii() {
        score_ascii(query.as_bytes(), haystack.as_bytes())
    } else {
        let q: Vec<char> = query.chars().collect();
        let h: Vec<char> = haystack.chars().collect();
        score_chars(&q, &h)
    }
}

/// Score a query against a haystack, lowercasing on the fly.
pub fn score(query: &str, haystack: &str) -> Option<f32> {
    let q = query.to_lowercase();
    let h = haystack.to_lowercase();
    score_lower(&q, &h)
}

fn score_ascii(q: &[u8], h: &[u8]) -> Option<f32> {
    let qlen = q.len();
    let hlen = h.len();
    if qlen > hlen {
        return None;
    }
    let mut prev = vec![NEG_INF; hlen];
    let mut cur = vec![NEG_INF; hlen];

    // First query character can start anywhere; leading characters are free.
    for (j, &hc) in h.iter().enumerate() {
        if hc == q[0] {
            let prev_ch = if j > 0 { Some(h[j - 1] as char) } else { None };
            prev[j] = MATCH_BASE + position_bonus(prev_ch, j == 0);
        }
    }

    for &qc in q.iter().skip(1) {
        let mut carry = NEG_INF;
        cur.fill(NEG_INF);
        for j in 0..hlen {
            if j >= 2 {
                carry = (carry - GAP_PENALTY).max(prev[j - 2] - GAP_PENALTY);
            }
            if h[j] != qc {
                continue;
            }
            let adjacent = if j > 0 {
                prev[j - 1] + CONSECUTIVE_BONUS
            } else {
                NEG_INF
            };
            let best_prev = adjacent.max(carry);
            if best_prev <= NEG_INF / 2.0 {
                continue;
            }
            let prev_ch = if j > 0 { Some(h[j - 1] as char) } else { None };
            cur[j] = best_prev + MATCH_BASE + position_bonus(prev_ch, j == 0);
        }
        std::mem::swap(&mut prev, &mut cur);
    }

    let best = prev.iter().copied().fold(NEG_INF, f32::max);
    if best <= NEG_INF / 2.0 {
        None
    } else {
        Some(best)
    }
}

fn score_chars(q: &[char], h: &[char]) -> Option<f32> {
    let qlen = q.len();
    let hlen = h.len();
    if qlen > hlen {
        return None;
    }
    let mut prev = vec![NEG_INF; hlen];
    let mut cur = vec![NEG_INF; hlen];
    for (j, &hc) in h.iter().enumerate() {
        if hc == q[0] {
            prev[j] =
                MATCH_BASE + position_bonus(if j > 0 { Some(h[j - 1]) } else { None }, j == 0);
        }
    }
    for &qc in q.iter().skip(1) {
        let mut carry = NEG_INF;
        cur.fill(NEG_INF);
        for j in 0..hlen {
            if j >= 2 {
                carry = (carry - GAP_PENALTY).max(prev[j - 2] - GAP_PENALTY);
            }
            if h[j] != qc {
                continue;
            }
            let adjacent = if j > 0 {
                prev[j - 1] + CONSECUTIVE_BONUS
            } else {
                NEG_INF
            };
            let best_prev = adjacent.max(carry);
            if best_prev <= NEG_INF / 2.0 {
                continue;
            }
            cur[j] = best_prev
                + MATCH_BASE
                + position_bonus(if j > 0 { Some(h[j - 1]) } else { None }, j == 0);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let best = prev.iter().copied().fold(NEG_INF, f32::max);
    if best <= NEG_INF / 2.0 {
        None
    } else {
        Some(best)
    }
}

/// Word-order-insensitive matching: every whitespace-separated term must be a
/// subsequence of the haystack. Useful for queries like "chrome google" while
/// typing.
pub fn score_terms(query_lower: &str, haystack_lower: &str) -> Option<f32> {
    let terms: Vec<&str> = query_lower.split_whitespace().collect();
    if terms.len() <= 1 {
        return score_lower(query_lower, haystack_lower);
    }
    let mut total = 0.0;
    for term in terms {
        total += score_lower(term, haystack_lower)?;
    }
    // Prefer direct ordered matching when it is available.
    let direct = score_lower(query_lower, haystack_lower);
    Some(direct.map_or(total, |d| d.max(total)))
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
}
