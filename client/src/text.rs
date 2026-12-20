//! Small text helpers that behave like the Python built-ins the prototype relies on (whitespace, slicing by character,
//! number formats, base64), so that the two implementations produce the same strings.

/// Python's `str.isspace()` for one character (also what `\s` matches in a Python `str` pattern).
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python's `str.strip()`.
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

/// Python's `s[:n]`: the first `n` characters (not bytes).
pub fn head(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Python's `\w` for one character. (Close to it: both mean "letter, digit or underscore" over Unicode.)
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The first code point of every run of decimal digits in Unicode (category Nd, Unicode 16): each run is the ten
/// digits 0 to 9 in order. Python's `\d`, `int()` and `float()` accept all of them.
const DIGIT_ZEROS: [u32; 76] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090,
    0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0,
    0xFF10, 0x104A0, 0x10D30, 0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0, 0x116D0, 0x116DA,
    0x11730, 0x118E0, 0x11950, 0x11BF0, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE,
    0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950, 0x1FBF0,
];

/// The value of a decimal digit: what Python's `\d` matches.
pub fn digit(c: char) -> Option<u32> {
    let c = c as u32;
    if c < 0x80 {
        return c.checked_sub(0x30).filter(|d| *d < 10);
    }
    DIGIT_ZEROS.iter().find(|z| (**z..**z + 10).contains(&c)).map(|z| c - z)
}

/// `-?\d+(?:\.\d+)?` at the start of `s`: (the number, the rest of `s`)
pub fn number_prefix(s: &str) -> Option<(f64, &str)> {
    let mut text = String::new();
    let mut rest = s;
    if let Some(r) = rest.strip_prefix('-') {
        text.push('-');
        rest = r;
    }
    let digits = |rest: &mut &str, text: &mut String| -> bool {
        let before = text.len();
        while let Some(d) = rest.chars().next().and_then(digit) {
            text.push(char::from_digit(d, 10).unwrap_or('0'));
            *rest = &rest[rest.chars().next().map_or(0, char::len_utf8)..];
        }
        text.len() > before
    };
    if !digits(&mut rest, &mut text) {
        return None;
    }
    if let Some(mut frac) = rest.strip_prefix('.') {
        let mut frac_text = String::from(".");
        if digits(&mut frac, &mut frac_text) {
            text.push_str(&frac_text);
            rest = frac;
        }
    }
    Some((text.parse::<f64>().unwrap_or(f64::INFINITY), rest))
}

/// Every non-overlapping match of `-?\d+(?:\.\d+)?`, as numbers.
pub fn numbers(s: &str) -> Vec<f64> {
    let (mut out, mut rest) = (Vec::new(), s);
    while let Some(c) = rest.chars().next() {
        match number_prefix(rest) {
            Some((n, after)) => {
                out.push(n);
                rest = after;
            }
            None => rest = &rest[c.len_utf8()..],
        }
    }
    out
}

/// The number `s` spells when all of it matches `-?\d+(?:\.\d+)?`.
pub fn whole_number(s: &str) -> Option<f64> {
    number_prefix(s).filter(|(_, rest)| rest.is_empty()).map(|(n, _)| n)
}

/// Python's `round(x)`: to the nearest integer, halves to the even one.
pub fn round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Python's `round(x, 1)`.
pub fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

/// digits and decimal exponent of a formatted `d.ddde±x` string
fn sci(s: &str) -> (bool, String, i32) {
    let (mant, exp) = s.split_once('e').unwrap_or((s, "0"));
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    (neg, digits, exp.parse().unwrap_or(0))
}

/// Python's `format(x, "g")`: six significant digits, trailing zeros removed.
pub fn fmt_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let (neg, digits, exp) = sci(&format!("{:.5e}", x));
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if !(-4..6).contains(&exp) {
        let mant = trim(&format!("{}.{}", &digits[..1], &digits[1..]));
        return format!("{}{}e{}{:02}", if neg { "-" } else { "" }, mant, if exp < 0 { "-" } else { "+" }, exp.abs());
    }
    trim(&format!("{:.*}", (5 - exp) as usize, x))
}

/// Python's `repr(x)` of a float: the shortest text that reads back as the same number.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let (neg, digits, exp) = sci(&format!("{:e}", x));
    let sign = if neg { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let mant = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits };
        return format!("{}{}e{}{:02}", sign, mant, if exp < 0 { "-" } else { "+" }, exp.abs());
    }
    if exp < 0 {
        return format!("{}0.{}{}", sign, "0".repeat((-exp - 1) as usize), digits);
    }
    let int_len = exp as usize + 1;
    if digits.len() <= int_len {
        format!("{}{}{}.0", sign, digits, "0".repeat(int_len - digits.len()))
    } else {
        format!("{}{}.{}", sign, &digits[..int_len], &digits[int_len..])
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Standard base64; characters outside the alphabet are skipped, decoding stops at the padding.
pub fn b64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        let Some(v) = B64.iter().position(|x| *x == c) else { continue };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_and_slices() {
        assert_eq!(strip(" \t a b\u{1f}\n"), "a b");
        assert_eq!(head("añb", 2), "añ");
        assert_eq!(head("ab", 5), "ab");
    }

    #[test]
    fn number_scan() {
        assert_eq!(numbers("click 10, -2.5 and 1.5.2 x-3 --4 5."), vec![10.0, -2.5, 1.5, 2.0, -3.0, -4.0, 5.0]);
        assert_eq!(whole_number("-12.5"), Some(-12.5));
        assert_eq!(whole_number("12"), Some(12.0));
        assert_eq!(numbers("\u{ff11}\u{ff10} \u{663}.\u{665}"), vec![10.0, 3.5]);
        assert_eq!(digit('\u{1d7d9}'), Some(1));
        assert_eq!(digit('x'), None);
        assert_eq!(digit('\u{b2}'), None);
        for bad in ["", "-", "1.", ".5", "1-2", "1 2", "x1", "1.2.3"] {
            assert_eq!(whole_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn python_number_formats() {
        // expected values: Python's format(x, "g") and repr(x)
        for (x, g, r) in [
            (100.0, "100", "100.0"),
            (1234.5, "1234.5", "1234.5"),
            (0.5, "0.5", "0.5"),
            (-3.0, "-3", "-3.0"),
            (1234567.0, "1.23457e+06", "1234567.0"),
            (0.00001234, "1.234e-05", "1.234e-05"),
            (0.0001, "0.0001", "0.0001"),
            (999999.5, "1e+06", "999999.5"),
            (1e16, "1e+16", "1e+16"),
            (123456789012345680.0, "1.23457e+17", "1.2345678901234568e+17"),
            (0.1 + 0.2, "0.3", "0.30000000000000004"),
            (0.0, "0", "0.0"),
            (2000.0, "2000", "2000.0"),
        ] {
            assert_eq!(fmt_g(x), g);
            assert_eq!(float_repr(x), r);
        }
        assert_eq!(round(0.5), 0);
        assert_eq!(round(1.5), 2);
        assert_eq!(round(2.5), 2);
        assert_eq!(round(-0.4), 0);
        assert_eq!(round1(12.34), 12.3);
    }

    #[test]
    fn base64_round_trip() {
        for (raw, enc) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(b64_encode(raw.as_bytes()), enc);
            assert_eq!(b64_decode(enc), raw.as_bytes());
        }
        assert_eq!(b64_decode("Zm9v\nYmFy"), b"foobar");
        assert_eq!(b64_encode(&[0xff, 0xd8, 0xff]), "/9j/");
    }
}
