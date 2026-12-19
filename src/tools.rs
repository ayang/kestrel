//! Inline developer utilities that share the calculator result slot:
//! date arithmetic, color conversion, base64 and SHA-256.

use crate::calculator::CalcResult;
use crate::util::now_unix;

/// Try to interpret `input` as one of the built-in local tools.
pub fn evaluate(input: &str) -> Option<CalcResult> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    try_date(raw, now_unix())
        .or_else(|| try_color(raw))
        .or_else(|| try_base64(raw))
        .or_else(|| try_sha256(raw))
}

fn done(expression: &str, answer: String, numeric: f64) -> Option<CalcResult> {
    Some(CalcResult {
        expression: expression.to_string(),
        answer,
        numeric,
    })
}

// ---------------------------------------------------------------------------
// Date arithmetic (UTC)
// ---------------------------------------------------------------------------

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_date(token: &str) -> Option<(i32, u32, u32)> {
    let mut parts = token.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=9999).contains(&year) {
        return None;
    }
    if month == 0 || month > 12 || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some((year, month, day))
}

fn format_date(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn try_date(input: &str, now_unix_secs: u64) -> Option<CalcResult> {
    let lower = input.to_lowercase();
    let today = (now_unix_secs / 86_400) as i64;

    if let Some(rest) = lower
        .strip_prefix("days until ")
        .or_else(|| lower.strip_prefix("days to "))
    {
        let (y, m, d) = parse_date(rest.trim())?;
        let diff = days_from_civil(y, m, d) - today;
        return done(
            input,
            format!("{diff} {}", plural(diff, "day", "days")),
            diff as f64,
        );
    }
    if let Some(rest) = lower.strip_prefix("days since ") {
        let (y, m, d) = parse_date(rest.trim())?;
        let diff = today - days_from_civil(y, m, d);
        return done(
            input,
            format!("{diff} {}", plural(diff, "day", "days")),
            diff as f64,
        );
    }
    if let Some(rest) = lower.strip_prefix("days between ") {
        let (left, right) = rest.split_once(" and ")?;
        let (y1, m1, d1) = parse_date(left.trim())?;
        let (y2, m2, d2) = parse_date(right.trim())?;
        let diff = days_from_civil(y2, m2, d2) - days_from_civil(y1, m1, d1);
        return done(
            input,
            format!("{diff} {}", plural(diff, "day", "days")),
            diff as f64,
        );
    }
    // `2026-12-19 + 30 days`, `2026-12-19 - 2 weeks`.
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if let [date, op, amount, unit] = tokens.as_slice() {
        if *op == "+" || *op == "-" {
            let (y, m, d) = parse_date(date)?;
            let amount: i64 = amount.parse().ok()?;
            let multiplier = match unit.to_lowercase().as_str() {
                "day" | "days" | "d" => 1,
                "week" | "weeks" | "w" => 7,
                _ => return None,
            };
            let delta = if *op == "+" { amount } else { -amount } * multiplier;
            let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + delta);
            return done(input, format_date(ny, nm, nd), delta as f64);
        }
    }
    // `unix 1700000000` / `unix 2026-12-19`
    if let Some(rest) = lower
        .strip_prefix("unix ")
        .or_else(|| lower.strip_prefix("timestamp "))
    {
        let token = rest.trim();
        if let Some((y, m, d)) = parse_date(token) {
            let seconds = days_from_civil(y, m, d) * 86_400;
            return done(input, format!("{seconds}"), seconds as f64);
        }
        let seconds: i64 = token.parse().ok()?;
        let days = seconds.div_euclid(86_400);
        let rem = seconds.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        let answer = format!(
            "{} {:02}:{:02}:{:02} UTC",
            format_date(y, m, d),
            rem / 3600,
            (rem % 3600) / 60,
            rem % 60
        );
        return done(input, answer, seconds as f64);
    }
    None
}

fn plural<'a>(value: i64, one: &'a str, many: &'a str) -> &'a str {
    if value == 1 || value == -1 {
        one
    } else {
        many
    }
}

// ---------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------

fn try_color(input: &str) -> Option<CalcResult> {
    let lower = input.trim().to_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        let digits: String = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect(),
            6 => hex.to_string(),
            _ => return None,
        };
        if !digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return None;
        }
        let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
        let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
        let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
        let (h, s, l) = rgb_to_hsl(r, g, b);
        return done(
            input,
            format!("rgb({r} {g} {b}) · hsl({h} {s}% {l}%)"),
            f64::from(r),
        );
    }
    if let Some(rest) = lower
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = rest
            .split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() != 3 {
            return None;
        }
        let mut channels = [0u8; 3];
        for (index, part) in parts.iter().enumerate() {
            let value: u32 = part.parse().ok()?;
            if value > 255 {
                return None;
            }
            channels[index] = value as u8;
        }
        let [r, g, b] = channels;
        let (h, s, l) = rgb_to_hsl(r, g, b);
        return done(
            input,
            format!("#{r:02x}{g:02x}{b:02x} · hsl({h} {s}% {l}%)"),
            f64::from(r),
        );
    }
    None
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let r = f64::from(r) / 255.0;
    let g = f64::from(g) / 255.0;
    let b = f64::from(b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let lightness = (max + min) / 2.0;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    let saturation = if delta == 0.0 {
        0.0
    } else {
        delta / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    (
        hue.round() as i32,
        (saturation * 100.0).round() as i32,
        (lightness * 100.0).round() as i32,
    )
}

// ---------------------------------------------------------------------------
// Base64
// ---------------------------------------------------------------------------

fn try_base64(input: &str) -> Option<CalcResult> {
    let lower = input.to_lowercase();
    let mut parts = lower.splitn(3, char::is_whitespace);
    let tool = parts.next()?;
    if tool != "base64" && tool != "b64" {
        return None;
    }
    let mode = parts.next()?;
    // Preserve the original casing of the payload.
    let mut payload_parts = input.trim().splitn(3, char::is_whitespace);
    let _ = payload_parts.next();
    let _ = payload_parts.next();
    let payload = payload_parts.next()?.trim();
    if payload.is_empty() {
        return None;
    }
    if matches!(mode, "encode" | "enc" | "e") {
        let encoded = base64_encode(payload.as_bytes());
        return done(input, encoded, 0.0);
    }
    if matches!(mode, "decode" | "dec" | "d") {
        let bytes = base64_decode(payload)?;
        let text = String::from_utf8(bytes).ok()?;
        return done(input, text, 0.0);
    }
    None
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut values = Vec::new();
    for ch in input.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == '=' {
            break;
        }
        let value = match ch {
            'A'..='Z' => ch as u8 - b'A',
            'a'..='z' => ch as u8 - b'a' + 26,
            '0'..='9' => ch as u8 - b'0' + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return None,
        };
        values.push(value);
    }
    if values.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        out.push((b0 << 2) | (b1 >> 4));
        if chunk.len() > 2 {
            let b2 = chunk[2];
            out.push((b1 << 4) | (b2 >> 2));
            if chunk.len() > 3 {
                let b3 = chunk[3];
                out.push((b2 << 6) | b3);
            }
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// SHA-256
// ---------------------------------------------------------------------------

fn try_sha256(input: &str) -> Option<CalcResult> {
    let trimmed = input.trim_start();
    let rest = trimmed.strip_prefix("sha256")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let payload = rest.trim_start();
    if payload.is_empty() {
        return None;
    }
    done(input, sha256_hex(payload.as_bytes()), 0.0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(input: &str) -> Option<String> {
        evaluate(input).map(|result| result.answer)
    }

    #[test]
    fn date_math_is_utc_and_deterministic() {
        let now = 1_797_638_400; // 2026-12-19 00:00:00 UTC
        let result = try_date("days until 2027-01-01", now).unwrap();
        assert_eq!(result.answer, "13 days");
        let result = try_date("days between 2026-01-01 and 2026-12-19", now).unwrap();
        assert_eq!(result.answer, "352 days");
        let result = try_date("2026-12-19 + 30 days", now).unwrap();
        assert_eq!(result.answer, "2027-01-18");
        let result = try_date("2026-12-19 - 2 weeks", now).unwrap();
        assert_eq!(result.answer, "2026-12-05");
        let result = try_date("unix 2026-12-19", now).unwrap();
        assert_eq!(result.answer, "1797638400");
        let result = try_date("unix 0", now).unwrap();
        assert_eq!(result.answer, "1970-01-01 00:00:00 UTC");
        assert!(try_date("2026-02-30 + 1 day", now).is_none());
    }

    #[test]
    fn color_conversion() {
        let result = evaluate("#ff8800").unwrap();
        assert!(
            result.answer.starts_with("rgb(255 136 0)"),
            "{}",
            result.answer
        );
        assert!(
            result.answer.contains("hsl(32 100% 50%)"),
            "{}",
            result.answer
        );
        let result = evaluate("#f80").unwrap();
        assert!(result.answer.starts_with("rgb(255 136 0)"));
        let result = evaluate("rgb(255, 136, 0)").unwrap();
        assert!(result.answer.starts_with("#ff8800"));
        assert!(evaluate("#zzzzzz").is_none());
    }

    #[test]
    fn base64_and_sha256() {
        assert_eq!(
            answer("base64 encode hello world").as_deref(),
            Some("aGVsbG8gd29ybGQ=")
        );
        assert_eq!(
            answer("base64 decode aGVsbG8gd29ybGQ=").as_deref(),
            Some("hello world")
        );
        assert!(answer("base64 decode !!!").is_none());
        assert_eq!(
            answer("sha256 hello").as_deref(),
            Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824")
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
