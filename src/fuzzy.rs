//! A small, allocation-light fuzzy subsequence matcher.
//!
//! Matches are scored with the familiar launcher heuristics: prefix and word
//! boundary matches score highly, consecutive characters get a bonus, and
//! scattered matches are penalised. Scoring is a single linear pass over the
//! haystack. Callers that score many haystacks should reuse a [`Scratch`]
//! buffer and prefilter with [`could_match_terms`] so rejected files cost only
//! a byte scan.

const MATCH_BASE: f32 = 1.0;
const START_BONUS: f32 = 3.0;
const BOUNDARY_BONUS: f32 = 1.4;
const CONSECUTIVE_BONUS: f32 = 2.2;
/// Cost of jumping from one word start to the next while matching initials
/// (for example `vsc` against `visual studio code`).
const ACRONYM_JUMP_PENALTY: f32 = 0.8;
/// Additional cost per skipped character for acronym jumps. Keeps initials of
/// adjacent words strong while damping accidental matches across long metadata.
const ACRONYM_GAP_RATE: f32 = 0.15;
/// Cost of skipping exactly one character in the middle of a word.
const TIGHT_GAP_PENALTY: f32 = 0.4;
/// Cost of skipping characters inside a word. Gaps larger than
/// [`MAX_MID_GAP`] are not allowed at all; initials-style matches must land on
/// word boundaries instead.
const MID_GAP_PENALTY: f32 = 1.0;
const MID_GAP_RATE: f32 = 0.25;
/// Maximum number of skipped characters allowed inside a word. Keeps short
/// in-word abbreviations (e.g. `ps` → `photoshop`) while rejecting accidental
/// scattered subsequences.
const MAX_MID_GAP: usize = 4;
const END_BOUNDARY_BONUS: f32 = 0.4;
/// Extra bonus when the whole haystack equals the query (exact token/name).
const EXACT_MATCH_BONUS: f32 = 1.0;
/// Mild preference for shorter haystacks (names over long metadata/paths).
const LENGTH_PENALTY: f32 = 0.02;
/// Matches below this per-query-character score are treated as non-matches.
const MIN_SCORE_PER_CHAR: f32 = 0.5;
const NEG: f32 = f32::NEG_INFINITY;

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

/// Reusable buffers for unicode scoring without allocating on every call.
#[derive(Default)]
pub struct Scratch {
    query_chars: Vec<char>,
    haystack_chars: Vec<char>,
    prev: Vec<f32>,
    cur: Vec<f32>,
}

impl Scratch {
    /// Score a query as a fuzzy match of `haystack`. Both inputs must already
    /// be lowercase, otherwise matching is case-sensitive.
    pub fn score_lower(&mut self, query: &str, haystack: &str) -> Option<f32> {
        if query.is_empty() {
            return Some(0.0);
        }
        if query.is_ascii() && haystack.is_ascii() {
            score_slice(
                query.as_bytes(),
                haystack.as_bytes(),
                |byte| is_boundary(byte as char),
                &mut self.prev,
                &mut self.cur,
            )
        } else {
            self.query_chars.clear();
            self.query_chars.extend(query.chars());
            self.haystack_chars.clear();
            self.haystack_chars.extend(haystack.chars());
            let q = std::mem::take(&mut self.query_chars);
            let h = std::mem::take(&mut self.haystack_chars);
            let result = score_slice(&q, &h, is_boundary, &mut self.prev, &mut self.cur);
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
/// Some subsequences are rejected as too scattered by the full matcher, so a
/// `true` here does not guarantee a score.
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

/// Dynamic-programming matcher. `prev[j]` holds the best score for matching
/// the prefix of the query up to the previous row, ending at `haystack[j]`.
/// Transitions are one of:
///
/// - consecutive match (large bonus),
/// - jump to a word boundary (acronym/initials, small fixed cost),
/// - skip one character inside a word (small cost),
/// - skip more characters inside a word (linear cost, usually rejected by the
///   minimum score floor).
///
/// The best previous state for word-boundary jumps and linear mid-word gaps is
/// tracked with running maxima, keeping each row O(haystack length).
fn score_slice<T: Copy + PartialEq>(
    q: &[T],
    h: &[T],
    is_sep: impl Fn(T) -> bool,
    prev: &mut Vec<f32>,
    cur: &mut Vec<f32>,
) -> Option<f32> {
    let m = q.len();
    let n = h.len();
    if m == 0 {
        return Some(0.0);
    }
    if m > n {
        return None;
    }

    prev.clear();
    prev.resize(n, NEG);
    let first = q[0];
    for j in 0..n {
        if h[j] == first {
            prev[j] = MATCH_BASE + position_bonus(j, h, &is_sep);
        }
    }

    cur.clear();
    cur.resize(n, NEG);
    for &wanted in q.iter().skip(1) {
        cur.fill(NEG);
        // Running maximum over k <= j - 2 for word-boundary jumps.
        let mut best_boundary_prev = NEG;
        for j in 0..n {
            if j >= 2 {
                let k = j - 2;
                let pk = prev[k];
                if pk != NEG {
                    let boundary_adjusted = pk + ACRONYM_GAP_RATE * k as f32;
                    if boundary_adjusted > best_boundary_prev {
                        best_boundary_prev = boundary_adjusted;
                    }
                }
            }
            if h[j] != wanted {
                continue;
            }
            let mut best = NEG;

            // Consecutive match.
            if j >= 1 {
                let pv = prev[j - 1];
                if pv != NEG {
                    let mut add = MATCH_BASE + CONSECUTIVE_BONUS;
                    if is_sep(h[j - 1]) {
                        add += BOUNDARY_BONUS;
                    }
                    best = best.max(pv + add);
                }
            }

            // Skip exactly one character inside a word.
            if j >= 2 && !is_sep(h[j - 1]) {
                let pv = prev[j - 2];
                if pv != NEG {
                    best = best.max(pv + MATCH_BASE - TIGHT_GAP_PENALTY);
                }
            }

            // Jump to a word boundary from any earlier match.
            if j >= 1 && is_sep(h[j - 1]) && best_boundary_prev != NEG {
                let candidate = best_boundary_prev + MATCH_BASE + BOUNDARY_BONUS
                    - ACRONYM_JUMP_PENALTY
                    - ACRONYM_GAP_RATE * (j as f32 - 1.0);
                best = best.max(candidate);
            }

            // Short mid-word gap (bounded so scattered matches cannot chain
            // across unrelated words). Larger gaps must use boundary jumps.
            if j >= 3 && !is_sep(h[j - 1]) {
                for gap in 2..=MAX_MID_GAP {
                    if j < gap + 1 {
                        break;
                    }
                    let pv = prev[j - gap - 1];
                    if pv == NEG {
                        continue;
                    }
                    let candidate = pv + MATCH_BASE - MID_GAP_PENALTY - MID_GAP_RATE * gap as f32;
                    best = best.max(candidate);
                }
            }

            cur[j] = best;
        }
        std::mem::swap(prev, cur);
    }

    let mut best = NEG;
    for j in 0..n {
        let score = prev[j];
        if score == NEG {
            continue;
        }
        let score = if j + 1 == n || is_sep(h[j + 1]) {
            score + END_BOUNDARY_BONUS
        } else {
            score
        };
        if score > best {
            best = score;
        }
    }
    if best == NEG {
        return None;
    }
    let exact = m == n && q.iter().zip(h.iter()).all(|(left, right)| left == right);
    let mut score = best - (LENGTH_PENALTY * (n - m) as f32).min(2.5);
    if exact {
        score += EXACT_MATCH_BONUS;
    }
    if score < MIN_SCORE_PER_CHAR * m as f32 {
        None
    } else {
        Some(score)
    }
}

fn position_bonus<T: Copy>(j: usize, haystack: &[T], is_sep: &impl Fn(T) -> bool) -> f32 {
    if j == 0 {
        START_BONUS
    } else if is_sep(haystack[j - 1]) {
        BOUNDARY_BONUS
    } else {
        0.0
    }
}

/// Score a query as a fuzzy match of `haystack`. Both inputs must already be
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

/// Minimum score a match must reach to be considered viable. Callers that
/// match against noisy metadata can require a multiple of this floor.
pub fn minimum_score(query_lower: &str) -> f32 {
    let chars = query_lower.chars().filter(|ch| !ch.is_whitespace()).count();
    MIN_SCORE_PER_CHAR * chars as f32
}

/// Stricter floor for confident matches. Short queries stay permissive so
/// typing the first characters still shows useful results, while three or more
/// characters must be reasonably contiguous or word-boundary aligned.
pub fn strong_minimum_score(query_lower: &str) -> f32 {
    let chars = query_lower.chars().filter(|ch| !ch.is_whitespace()).count();
    if chars <= 2 {
        MIN_SCORE_PER_CHAR * chars as f32
    } else {
        1.2 * chars as f32
    }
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
        let exact = score("notes", "notes").unwrap();
        let prefixed = score("notes", "notes.txt").unwrap();
        let embedded = score("notes", "my notes").unwrap();
        assert!(exact > prefixed, "{exact} vs {prefixed}");
        assert!(prefixed > embedded, "{prefixed} vs {embedded}");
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
        let vsc = score("vsc", "visual studio code").unwrap();
        assert!(
            vsc >= strong_minimum_score("vsc"),
            "acronym should remain a confident match: {vsc}"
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
    fn contiguous_matches_beat_scattered_paths_and_noise() {
        let filename = score("pdf", "report.pdf").unwrap();
        let path = score("pdf", "pictures/drafts/final.txt").unwrap();
        assert!(
            filename > path,
            "contiguous file name ({filename}) should beat scattered path ({path})"
        );
        let noise = "qt creator org.qt-project.qtcreator the ide of choice for qt development";
        assert!(
            score("pdf", noise).is_none(),
            "unrelated metadata should not match pdf"
        );
        let translation_blob = "camera camera kamera caméra kamera fotocjamare càmera";
        assert!(
            score("pdf", translation_blob).is_none(),
            "scattered letters in translations should not match"
        );
    }

    #[test]
    fn contiguous_run_wins_even_with_earlier_scattered_characters() {
        let filename = score("pdf", "document.pdf").unwrap();
        let earlier = score("pdf", "program files/document.pdf").unwrap();
        assert!(filename > earlier, "{filename} vs {earlier}");
        assert!(
            earlier > 8.0,
            "contiguous pdf should score highly: {earlier}"
        );
    }

    #[test]
    fn long_metadata_noise_falls_below_strong_floor() {
        let haystack =
            "widget factory org.gtk.widgetfactory4 a showcase for gtk widgets, designed for testing themes. gtk4-widget-factory";
        let value = score("notes", haystack);
        assert!(
            value.is_none_or(|score| score < strong_minimum_score("notes")),
            "noisy metadata should not be a confident match: {value:?}"
        );
    }

    #[test]
    fn prefilter_is_a_necessary_condition() {
        for (query, haystack) in [
            ("file", "file.txt"),
            ("xyz", "file.txt"),
            ("fi", "my file.txt"),
            ("zzz", "my file.txt"),
            ("", "file"),
            ("ff", "file"),
            ("chrome google", "google chrome"),
            ("zzz google", "google chrome"),
        ] {
            if score_terms(query, haystack).is_some() {
                assert!(
                    could_match_terms(query, haystack),
                    "query={query:?} haystack={haystack:?}"
                );
            }
        }
        // A subsequence exists, but the letters are too scattered to score.
        let noise = "qt creator org.qt-project.qtcreator the ide of choice for qt development";
        assert!(could_match_terms("pdf", noise));
        assert!(score_terms("pdf", noise).is_none());
    }
}
