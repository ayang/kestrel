//! Inline calculator and unit converter.
//!
//! Everything is evaluated locally with a small recursive-descent parser. No
//! `eval`-style execution or network access is involved.

const MAX_INPUT: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct CalcResult {
    /// What the user typed, normalised for display.
    pub expression: String,
    /// The formatted answer, without the leading `=`.
    pub answer: String,
    pub numeric: f64,
}

#[derive(Clone, Debug)]
enum CalcError {
    Syntax,
    Math,
}

impl CalcError {
    fn message(&self) -> &'static str {
        match self {
            CalcError::Syntax => crate::i18n::tr("Invalid expression"),
            CalcError::Math => crate::i18n::tr("Cannot evaluate this expression"),
        }
    }
}

/// Try to interpret `input` as a calculation or unit conversion.
pub fn evaluate_query(input: &str) -> Option<CalcResult> {
    let raw = input.trim();
    if raw.is_empty() || raw.len() > MAX_INPUT {
        return None;
    }
    if let Some(result) = crate::tools::evaluate(raw) {
        return Some(result);
    }
    if let Some(result) = try_unit_conversion(raw) {
        return Some(result);
    }
    if !looks_like_math(raw) {
        return None;
    }
    let expression = normalize(raw);
    let mut parser = Parser::new(&expression);
    match parser.parse_all() {
        Ok(value) if value.is_finite() => Some(CalcResult {
            expression: raw.to_string(),
            answer: format_number(value),
            numeric: value,
        }),
        _ => None,
    }
}

/// A short reason why an expression-looking input failed, for tests and debug output.
pub fn describe_error(input: &str) -> Option<&'static str> {
    let raw = input.trim();
    if raw.is_empty() || raw.len() > MAX_INPUT || !looks_like_math(raw) {
        return None;
    }
    let expression = normalize(raw);
    let mut parser = Parser::new(&expression);
    match parser.parse_all() {
        Ok(value) if value.is_finite() => None,
        Ok(_) => Some(CalcError::Math.message()),
        Err(error) => Some(error.message()),
    }
}

fn looks_like_math(input: &str) -> bool {
    let has_digit = input.chars().any(|ch| ch.is_ascii_digit());
    if !has_digit {
        return false;
    }
    input
        .chars()
        .any(|ch| "+-*/^%()×÷−".contains(ch) || ch.is_ascii_alphabetic() || ch == 'π')
}

fn normalize(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '×' | '·' => out.push('*'),
            '÷' => out.push('/'),
            '−' => out.push('-'),
            'π' => out.push_str("pi"),
            ',' => {}
            _ => out.push(ch),
        }
    }
    // Turn "20% of 500" into "20% * 500" without touching words inside names.
    let lower = out.to_lowercase();
    if lower.contains(" of ") {
        out = replace_ci(&out, " of ", " * ");
    }
    out
}

fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    let lower = haystack.to_lowercase();
    let needle_lower = needle.to_lowercase();
    let mut out = String::with_capacity(haystack.len());
    let mut start = 0;
    while let Some(found) = lower[start..].find(&needle_lower) {
        let index = start + found;
        out.push_str(&haystack[start..index]);
        out.push_str(replacement);
        start = index + needle_lower.len();
    }
    out.push_str(&haystack[start..]);
    out
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn parse_all(&mut self) -> Result<f64, CalcError> {
        let value = self.parse_expression()?;
        self.skip_ws();
        if self.pos == self.input.len() {
            Ok(value)
        } else {
            Err(CalcError::Syntax)
        }
    }

    fn parse_expression(&mut self) -> Result<f64, CalcError> {
        let mut value = self.parse_term()?;
        loop {
            self.skip_ws();
            match self.peek_char() {
                Some('+') => {
                    self.pos += 1;
                    value += self.parse_term()?;
                }
                Some('-') => {
                    self.pos += 1;
                    value -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn parse_term(&mut self) -> Result<f64, CalcError> {
        let mut value = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.peek_char() {
                Some('*') => {
                    self.pos += 1;
                    value *= self.parse_unary()?;
                }
                Some('/') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs == 0.0 {
                        return Err(CalcError::Math);
                    }
                    value /= rhs;
                }
                Some('(') => {
                    // Implicit multiplication: 2(3 + 4)
                    value *= self.parse_unary()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn parse_unary(&mut self) -> Result<f64, CalcError> {
        self.skip_ws();
        match self.peek_char() {
            Some('-') => {
                self.pos += 1;
                Ok(-self.parse_unary()?)
            }
            Some('+') => {
                self.pos += 1;
                self.parse_unary()
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<f64, CalcError> {
        let base = self.parse_postfix()?;
        self.skip_ws();
        if self.peek_char() == Some('^') {
            self.pos += 1;
            let exponent = self.parse_unary()?;
            let result = base.powf(exponent);
            if result.is_nan() || result.is_infinite() {
                return Err(CalcError::Math);
            }
            Ok(result)
        } else {
            Ok(base)
        }
    }

    fn parse_postfix(&mut self) -> Result<f64, CalcError> {
        let mut value = self.parse_primary()?;
        loop {
            self.skip_ws();
            if self.peek_char() == Some('%') {
                self.pos += 1;
                value /= 100.0;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn parse_primary(&mut self) -> Result<f64, CalcError> {
        self.skip_ws();
        let Some(ch) = self.peek_char() else {
            return Err(CalcError::Syntax);
        };
        if ch == '(' {
            self.pos += 1;
            let value = self.parse_expression()?;
            self.skip_ws();
            if self.peek_char() != Some(')') {
                return Err(CalcError::Syntax);
            }
            self.pos += 1;
            return Ok(value);
        }
        if ch.is_ascii_digit() || ch == '.' {
            return self.parse_number();
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let ident = self.parse_identifier();
            let lower = ident.to_ascii_lowercase();
            if let Some(value) = constant(&lower) {
                return Ok(value);
            }
            self.skip_ws();
            if self.peek_char() != Some('(') {
                return Err(CalcError::Syntax);
            }
            self.pos += 1;
            let argument = self.parse_expression()?;
            self.skip_ws();
            if self.peek_char() != Some(')') {
                return Err(CalcError::Syntax);
            }
            self.pos += 1;
            return apply_function(&lower, argument).ok_or(CalcError::Math);
        }
        Err(CalcError::Syntax)
    }

    fn parse_number(&mut self) -> Result<f64, CalcError> {
        let start = self.pos;
        let bytes = self.input.as_bytes();
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos < bytes.len() && bytes[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.pos < bytes.len() && (bytes[self.pos] == b'e' || bytes[self.pos] == b'E') {
            let save = self.pos;
            self.pos += 1;
            if self.pos < bytes.len() && (bytes[self.pos] == b'+' || bytes[self.pos] == b'-') {
                self.pos += 1;
            }
            let digit_start = self.pos;
            while self.pos < bytes.len() && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == digit_start {
                self.pos = save;
            }
        }
        let text = &self.input[start..self.pos];
        text.parse::<f64>().map_err(|_| CalcError::Syntax)
    }

    fn parse_identifier(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.input[start..self.pos].to_string()
    }

    fn peek_char(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }
}

fn constant(name: &str) -> Option<f64> {
    match name {
        "pi" => Some(std::f64::consts::PI),
        "e" => Some(std::f64::consts::E),
        "tau" => Some(std::f64::consts::TAU),
        _ => None,
    }
}

fn apply_function(name: &str, x: f64) -> Option<f64> {
    let value = match name {
        "sqrt" => x.sqrt(),
        "cbrt" => x.cbrt(),
        "abs" => x.abs(),
        "sin" => x.sin(),
        "cos" => x.cos(),
        "tan" => x.tan(),
        "asin" => x.asin(),
        "acos" => x.acos(),
        "atan" => x.atan(),
        "sinh" => x.sinh(),
        "cosh" => x.cosh(),
        "tanh" => x.tanh(),
        "ln" => x.ln(),
        "log" | "log10" => x.log10(),
        "log2" => x.log2(),
        "exp" => x.exp(),
        "round" => x.round(),
        "floor" => x.floor(),
        "ceil" => x.ceil(),
        "trunc" => x.trunc(),
        "sign" => {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        _ => return None,
    };
    if value.is_finite() {
        Some(value)
    } else {
        None
    }
}

fn group_integer(text: &str) -> String {
    let (sign, digits) = if let Some(rest) = text.strip_prefix('-') {
        ("-", rest)
    } else {
        ("", text)
    };
    let mut out = String::new();
    let len = digits.len();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (len - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

/// Format a number for display: grouped thousands for ordinary magnitudes and
/// scientific notation for very large or small values.
pub fn format_number(value: f64) -> String {
    if value == 0.0 || value.abs() < 1e-12 {
        return "0".to_string();
    }
    let abs = value.abs();
    if abs >= 1e15 || abs < 1e-9 {
        let text = format!("{value:.8e}");
        return trim_scientific(text);
    }
    let mut text = format!("{value:.10}");
    if let Some(dot) = text.find('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        let _ = dot;
    }
    let (integer, fraction) = match text.split_once('.') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (text, None),
    };
    let grouped = group_integer(&integer);
    match fraction {
        Some(frac) => format!("{grouped}.{frac}"),
        None => grouped,
    }
}

fn trim_scientific(text: String) -> String {
    if let Some((mantissa, exponent)) = text.split_once('e') {
        let mut mantissa = mantissa.to_string();
        while mantissa.ends_with('0') {
            mantissa.pop();
        }
        if mantissa.ends_with('.') {
            mantissa.pop();
        }
        format!("{mantissa}e{exponent}")
    } else {
        text
    }
}

// ---------------------------------------------------------------------------
// Unit conversion
// ---------------------------------------------------------------------------

struct Unit {
    symbol: &'static str,
    /// Canonical identifier used to match source and destination families.
    family: &'static str,
    /// Multiplier to the family's base unit (temperature handled separately).
    factor: f64,
}

fn lookup_unit(token: &str) -> Option<Unit> {
    let token = token.trim().to_lowercase();
    let unit = |symbol, family, factor| {
        Some(Unit {
            symbol,
            family,
            factor,
        })
    };
    match token.as_str() {
        // Length (base: metre)
        "m" | "meter" | "meters" | "metre" | "metres" => unit("m", "length", 1.0),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => {
            unit("km", "length", 1000.0)
        }
        "cm" => unit("cm", "length", 0.01),
        "mm" => unit("mm", "length", 0.001),
        "mi" | "mile" | "miles" => unit("mi", "length", 1609.344),
        "yd" | "yard" | "yards" => unit("yd", "length", 0.9144),
        "ft" | "foot" | "feet" => unit("ft", "length", 0.3048),
        "in" | "inch" | "inches" => unit("in", "length", 0.0254),
        "nmi" | "nauticalmile" => unit("nmi", "length", 1852.0),
        "ly" | "lightyear" => unit("ly", "length", 9.4607304725808e15),
        // Mass (base: kilogram)
        "kg" | "kilogram" | "kilograms" => unit("kg", "mass", 1.0),
        "g" | "gram" | "grams" => unit("g", "mass", 0.001),
        "mg" => unit("mg", "mass", 1e-6),
        "lb" | "lbs" | "pound" | "pounds" => unit("lb", "mass", 0.45359237),
        "oz" | "ounce" | "ounces" => unit("oz", "mass", 0.028349523125),
        "st" | "stone" | "stones" => unit("st", "mass", 6.35029318),
        "t" | "tonne" | "tonnes" => unit("t", "mass", 1000.0),
        // Data (base: byte, decimal by default)
        "b" | "byte" | "bytes" => unit("B", "data", 1.0),
        "kb" | "kilobyte" | "kilobytes" => unit("kB", "data", 1e3),
        "mb" | "megabyte" | "megabytes" => unit("MB", "data", 1e6),
        "gb" | "gigabyte" | "gigabytes" => unit("GB", "data", 1e9),
        "tb" | "terabyte" | "terabytes" => unit("TB", "data", 1e12),
        "kib" => unit("KiB", "data", 1024.0),
        "mib" => unit("MiB", "data", 1024.0 * 1024.0),
        "gib" => unit("GiB", "data", 1024.0 * 1024.0 * 1024.0),
        "tib" => unit("TiB", "data", 1024.0 * 1024.0 * 1024.0 * 1024.0),
        // Time (base: second)
        "ms" | "millisecond" | "milliseconds" => unit("ms", "time", 0.001),
        "s" | "sec" | "second" | "seconds" => unit("s", "time", 1.0),
        "min" | "minute" | "minutes" => unit("min", "time", 60.0),
        "h" | "hr" | "hour" | "hours" => unit("h", "time", 3600.0),
        "day" | "days" => unit("day", "time", 86_400.0),
        "week" | "weeks" => unit("week", "time", 604_800.0),
        "year" | "years" => unit("year", "time", 31_557_600.0),
        // Volume (base: litre)
        "l" | "liter" | "liters" | "litre" | "litres" => unit("L", "volume", 1.0),
        "ml" => unit("mL", "volume", 0.001),
        "gal" | "gallon" | "gallons" => unit("gal", "volume", 3.785411784),
        "qt" | "quart" | "quarts" => unit("qt", "volume", 0.946352946),
        "pt" | "pint" | "pints" => unit("pt", "volume", 0.473176473),
        "cup" | "cups" => unit("cup", "volume", 0.2365882365),
        "floz" => unit("fl oz", "volume", 0.0295735295625),
        // Speed (base: metre per second)
        "m/s" | "mps" => unit("m/s", "speed", 1.0),
        "km/h" | "kmh" | "kph" => unit("km/h", "speed", 1.0 / 3.6),
        "mph" => unit("mph", "speed", 0.44704),
        "knot" | "knots" | "kn" => unit("kn", "speed", 0.514_444_444_444),
        // Temperature
        "c" | "°c" | "celsius" => unit("°C", "temperature", 1.0),
        "f" | "°f" | "fahrenheit" => unit("°F", "temperature", 1.0),
        "k" | "kelvin" => unit("K", "temperature", 1.0),
        _ => None,
    }
}

fn split_number_unit(token: &str) -> Option<(f64, &str)> {
    let bytes = token.as_bytes();
    let mut pos = 0;
    while pos < bytes.len()
        && (bytes[pos].is_ascii_digit() || bytes[pos] == b'.' || bytes[pos] == b'-')
    {
        pos += 1;
    }
    if pos == 0 {
        return None;
    }
    let (number, unit) = token.split_at(pos);
    if unit.is_empty() {
        return None;
    }
    let value = number.parse::<f64>().ok()?;
    Some((value, unit))
}

fn try_unit_conversion(input: &str) -> Option<CalcResult> {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let (number, from, to) = match tokens.as_slice() {
        [number, from, connector, to]
            if connector.eq_ignore_ascii_case("to") || connector.eq_ignore_ascii_case("in") =>
        {
            (number.parse::<f64>().ok()?, *from, *to)
        }
        [number_unit, connector, to]
            if connector.eq_ignore_ascii_case("to") || connector.eq_ignore_ascii_case("in") =>
        {
            let (number, from) = split_number_unit(number_unit)?;
            (number, from, *to)
        }
        _ => return None,
    };
    // `in` is also a unit, so "10 in to cm" is handled by the first arm.
    let source = lookup_unit(from)?;
    let target = lookup_unit(to)?;
    if source.family != target.family {
        return None;
    }
    let converted = if source.family == "temperature" {
        let celsius = match source.symbol {
            "°C" => number,
            "°F" => (number - 32.0) * 5.0 / 9.0,
            "K" => number - 273.15,
            _ => return None,
        };
        match target.symbol {
            "°C" => celsius,
            "°F" => celsius * 9.0 / 5.0 + 32.0,
            "K" => celsius + 273.15,
            _ => return None,
        }
    } else {
        number * source.factor / target.factor
    };
    if !converted.is_finite() {
        return None;
    }
    Some(CalcResult {
        expression: input.to_string(),
        answer: format!("{} {}", format_number(converted), target.symbol),
        numeric: converted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(input: &str) -> Option<String> {
        evaluate_query(input).map(|result| result.answer)
    }

    #[test]
    fn arithmetic_precedence() {
        assert_eq!(answer("2 + 3 * 4").as_deref(), Some("14"));
        assert_eq!(answer("(2 + 3) * 4").as_deref(), Some("20"));
        assert_eq!(answer("2^3^2").as_deref(), Some("512"));
        assert_eq!(answer("-2^2").as_deref(), Some("-4"));
        assert_eq!(answer("2^-2").as_deref(), Some("0.25"));
        assert_eq!(answer("1 / 400").as_deref(), Some("0.0025"));
    }

    #[test]
    fn percentages_and_functions() {
        assert_eq!(answer("15% of 200").as_deref(), Some("30"));
        assert_eq!(answer("sqrt(144)").as_deref(), Some("12"));
        assert_eq!(answer("round(2.6)").as_deref(), Some("3"));
        assert_eq!(answer("log(1000)").as_deref(), Some("3"));
        assert_eq!(answer("2(3 + 4)").as_deref(), Some("14"));
    }

    #[test]
    fn thousands_are_grouped_and_commas_accepted() {
        assert_eq!(answer("1,234 + 1").as_deref(), Some("1,235"));
        assert_eq!(answer("1200 * 1000").as_deref(), Some("1,200,000"));
    }

    #[test]
    fn units_convert() {
        assert_eq!(answer("10 km to mi").as_deref(), Some("6.2137119224 mi"));
        assert_eq!(answer("100 f to c").as_deref(), Some("37.7777777778 °C"));
        assert_eq!(
            answer("2 gb to mib").as_deref(),
            Some("1,907.3486328125 MiB")
        );
        assert_eq!(answer("10 m/s to km/h").as_deref(), Some("36 km/h"));
        assert_eq!(answer("1 day to hours").as_deref(), Some("24 h"));
        assert!(answer("10 kg to km").is_none());
    }

    #[test]
    fn invalid_or_plain_input_is_ignored() {
        assert!(evaluate_query("hello").is_none());
        assert!(evaluate_query("2024").is_none());
        assert!(evaluate_query("1 / 0").is_none());
        assert!(evaluate_query("sqrt(-1)").is_none());
        assert!(evaluate_query("2 +").is_none());
        assert!(evaluate_query("x + 1").is_none());
        assert!(describe_error("2 +").is_some());
    }

    #[test]
    fn unicode_operators() {
        assert_eq!(answer("6 × 7").as_deref(), Some("42"));
        assert_eq!(answer("8 ÷ 2").as_deref(), Some("4"));
        assert_eq!(answer("π * 2").as_deref(), Some("6.2831853072"));
    }
}
