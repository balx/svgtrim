//! Helpers reproducing JavaScript semantics that svgo's output depends on:
//! number formatting/parsing, `Math.round`, whitespace and `trim`.

/// `Number.prototype.toString()` (radix 10).
pub fn num_to_string(x: f64) -> String {
    let mut out = String::new();
    write_num(&mut out, x);
    out
}

pub fn write_num(out: &mut String, x: f64) {
    if x.is_nan() {
        out.push_str("NaN");
        return;
    }
    if x == 0.0 {
        out.push('0');
        return;
    }
    if x.is_infinite() {
        out.push_str(if x < 0.0 { "-Infinity" } else { "Infinity" });
        return;
    }
    if x < 0.0 {
        out.push('-');
    }
    // Fast path for integers that fit exactly.
    let a = x.abs();
    if a < 1e15 && a.fract() == 0.0 {
        push_u64(out, a as u64);
        return;
    }
    if short_decimal(out, a) {
        return;
    }
    write_shortest(out, a);
}

/// Shortest round-trip digits formatted per Number::toString (a > 0).
fn write_shortest(out: &mut String, a: f64) {
    let mut sci = StackBuf::new();
    {
        use std::fmt::Write;
        let _ = write!(sci, "{:e}", a);
    }
    let (mant, exp) = sci.as_str().split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let mut dbuf = [0u8; 32];
    let mut dn = 0;
    for &c in mant.as_bytes() {
        if c != b'.' {
            dbuf[dn] = c;
            dn += 1;
        }
    }
    let digits = std::str::from_utf8(&dbuf[..dn]).unwrap();
    let k = digits.len() as i32;
    let n = exp + 1;
    if k <= n && n <= 21 {
        out.push_str(digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 < 0 { '-' } else { '+' });
        use std::fmt::Write;
        let _ = write!(out, "{}", (n - 1).abs());
    }
}

/// Decimal digits of `v` into `buf`, returning the start index.
fn u64_digits(buf: &mut [u8; 20], mut v: u64) -> usize {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    i
}

fn push_u64(out: &mut String, v: u64) {
    let mut buf = [0u8; 20];
    let i = u64_digits(&mut buf, v);
    for &c in &buf[i..] {
        out.push(c as char);
    }
}

const POW10: [f64; 16] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
];

/// Shortest-digits fast path for values like 12.345: if `a == m / 10^k`
/// (verified by an exact round trip) with m < 10^15, the decimal m*10^-k is
/// the unique shortest representation (two different decimals of <= 15
/// significant digits can't round to the same double).
fn short_decimal(out: &mut String, a: f64) -> bool {
    if !(1e-6..1e15).contains(&a) {
        return false;
    }
    for (k, &p) in POW10.iter().enumerate().skip(1) {
        let m = a * p;
        if m >= 1e15 {
            return false;
        }
        if m.fract() == 0.0 && m / p == a {
            let mut m = m as u64;
            let mut k = k;
            while k > 0 && m.is_multiple_of(10) {
                m /= 10;
                k -= 1;
            }
            let mut db = [0u8; 20];
            let start = u64_digits(&mut db, m);
            let digits = &db[start..];
            // assemble "int.frac" / "0.000frac" in one buffer, then one push_str
            let mut buf = [0u8; 40];
            let mut n = 0;
            let mut put = |bytes: &[u8]| {
                buf[n..n + bytes.len()].copy_from_slice(bytes);
                n += bytes.len();
            };
            if digits.len() > k {
                put(&digits[..digits.len() - k]);
                if k > 0 {
                    put(b".");
                    put(&digits[digits.len() - k..]);
                }
            } else {
                put(b"0.");
                for _ in 0..k - digits.len() {
                    put(b"0");
                }
                put(digits);
            }
            for &c in &buf[..n] {
                out.push(c as char);
            }
            return true;
        }
    }
    false
}

/// `Number.prototype.toFixed(digits)`.
pub fn to_fixed(x: f64, digits: usize) -> String {
    let mut buf = StackBuf::new();
    if digits > 40 || !write_fixed(&mut buf, x, digits) {
        return to_fixed_slow(x, digits);
    }
    buf.as_str().to_string()
}

/// `Number(x.toFixed(digits))` without allocating.
pub fn round_fixed(x: f64, digits: usize) -> f64 {
    let mut buf = StackBuf::new();
    if digits > 40 || !write_fixed(&mut buf, x, digits) {
        return to_number(&to_fixed_slow(x, digits));
    }
    buf.as_str().parse::<f64>().unwrap_or(f64::NAN)
}

struct StackBuf {
    b: [u8; 96],
    n: usize,
}

impl StackBuf {
    fn new() -> StackBuf {
        StackBuf { b: [0; 96], n: 0 }
    }
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.b[..self.n]).unwrap()
    }
}

impl std::fmt::Write for StackBuf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let e = self.n + s.len();
        if e > self.b.len() {
            return Err(std::fmt::Error);
        }
        self.b[self.n..e].copy_from_slice(s.as_bytes());
        self.n = e;
        Ok(())
    }
}

/// Fast path for finite |x| < 1e21 without exact ties; false means "use the slow path".
fn write_fixed(buf: &mut StackBuf, x: f64, digits: usize) -> bool {
    use std::fmt::Write;
    if !x.is_finite() || x.abs() >= 1e21 {
        return false;
    }
    let a = x.abs();
    let t = a * 2f64.powi(digits as i32 + 1);
    if t.fract() == 0.0 && t % 2.0 == 1.0 {
        return false;
    }
    if x < 0.0 && buf.write_char('-').is_err() {
        return false;
    }
    write!(buf, "{:.*}", digits, a).is_ok()
}

fn to_fixed_slow(x: f64, digits: usize) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.abs() >= 1e21 {
        return num_to_string(x);
    }
    let neg = x < 0.0;
    let a = x.abs();
    // Rust rounds exact ties to even; JS picks the larger magnitude.
    let t = a * 2f64.powi(digits as i32 + 1);
    let tie = t.fract() == 0.0 && t % 2.0 == 1.0;
    let mut s = if tie {
        let mut s = format!("{:.*}", digits + 1, a);
        s.pop(); // trailing '5'
        if digits == 0 {
            s.pop(); // '.'
        }
        increment_decimal(&mut s);
        s
    } else {
        format!("{:.*}", digits, a)
    };
    if neg {
        s.insert(0, '-');
    }
    s
}

fn increment_decimal(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    let mut i = bytes.len();
    loop {
        if i == 0 {
            bytes.insert(0, b'1');
            break;
        }
        i -= 1;
        match bytes[i] {
            b'.' => continue,
            b'9' => bytes[i] = b'0',
            d => {
                bytes[i] = d + 1;
                break;
            }
        }
    }
    *s = String::from_utf8(bytes).unwrap();
}

/// `Math.round`.
pub fn round(x: f64) -> f64 {
    if !x.is_finite() || x.fract() == 0.0 {
        return x;
    }
    let f = x.floor();
    let r = if x - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 && x < 0.0 { -0.0 } else { r }
}

/// svgo's `toFixed` helper from lib/svgo/tools.js: `Math.round(num * 10**p) / 10**p`.
pub fn svgo_to_fixed(num: f64, precision: i32) -> f64 {
    let pow = 10f64.powi(precision);
    round(num * pow) / pow
}

/// `10 ** p` for integer p (exact for 0 <= p <= 22).
pub fn pow10(p: i32) -> f64 {
    const T: [f64; 23] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
        1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
    ];
    if (0..=22).contains(&p) {
        T[p as usize]
    } else {
        10f64.powi(p)
    }
}

/// JavaScript `\s` / WhiteSpace + LineTerminator.
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `String.prototype.trim`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn trim_start(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// Length of a decimal literal prefix (`StrUnsignedDecimalLiteral` with optional sign).
fn decimal_prefix_len(s: &[u8]) -> usize {
    let mut i = 0;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    let mut has_digits = i > int_start;
    if i < s.len() && s[i] == b'.' {
        let j = i + 1;
        let mut k = j;
        while k < s.len() && s[k].is_ascii_digit() {
            k += 1;
        }
        if k > j || has_digits {
            has_digits = has_digits || k > j;
            i = k;
        }
    }
    if !has_digits {
        return 0;
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        let mut j = i + 1;
        if j < s.len() && (s[j] == b'+' || s[j] == b'-') {
            j += 1;
        }
        let k = j;
        while j < s.len() && s[j].is_ascii_digit() {
            j += 1;
        }
        if j > k {
            i = j;
        }
    }
    i
}

fn parse_decimal(s: &str) -> f64 {
    // Rust's parser rejects a trailing '.' ("5.") and leading '+' is fine.
    if let Ok(v) = s.parse::<f64>() {
        return v;
    }
    let t = s.replace(".e", "e").replace(".E", "E");
    let t = t.strip_suffix('.').unwrap_or(&t);
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `parseFloat`.
pub fn parse_float(s: &str) -> f64 {
    let s = trim_start(s);
    let b = s.as_bytes();
    let len = decimal_prefix_len(b);
    if len == 0 {
        let (sign, rest) = match b.first() {
            Some(b'-') => (-1.0, &s[1..]),
            Some(b'+') => (1.0, &s[1..]),
            _ => (1.0, s),
        };
        if rest.starts_with("Infinity") {
            return sign * f64::INFINITY;
        }
        return f64::NAN;
    }
    parse_decimal(&s[..len])
}

/// `Number(string)`.
pub fn to_number(s: &str) -> f64 {
    let s = trim(s);
    if s.is_empty() {
        return 0.0;
    }
    let b = s.as_bytes();
    if b.len() > 2 && b[0] == b'0' {
        let radix = match b[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut v = 0f64;
            for &c in &b[2..] {
                match (c as char).to_digit(radix) {
                    Some(d) => v = v * radix as f64 + d as f64,
                    None => return f64::NAN,
                }
            }
            return v;
        }
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if decimal_prefix_len(b) == b.len() {
        parse_decimal(s)
    } else {
        f64::NAN
    }
}

/// `Number.isInteger`.
pub fn is_integer(x: f64) -> bool {
    x.is_finite() && x.trunc() == x
}

/// Length of a string in UTF-16 code units, as JS `.length` reports.
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `encodeURI`.
pub fn encode_uri(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

/// `decodeURI`. Returns None where JS would throw a URIError.
pub fn decode_uri(s: &str) -> Option<String> {
    if !s.contains('%') {
        return Some(s.to_string());
    }
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |i: usize| -> Option<u8> {
        if b.get(i) != Some(&b'%') {
            return None;
        }
        let h = b.get(i + 1..i + 3)?;
        if !h.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
    };
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let first = hex(i)?;
        if first < 0x80 {
            // reserved characters stay encoded
            if ";/?:@&=+$,#".contains(first as char) {
                out.extend_from_slice(&b[i..i + 3]);
            } else {
                out.push(first);
            }
            i += 3;
            continue;
        }
        let n = if first & 0xe0 == 0xc0 {
            2
        } else if first & 0xf0 == 0xe0 {
            3
        } else if first & 0xf8 == 0xf0 {
            4
        } else {
            return None;
        };
        let mut bytes = vec![first];
        let mut j = i + 3;
        for _ in 1..n {
            let v = hex(j)?;
            if v & 0xc0 != 0x80 {
                return None;
            }
            bytes.push(v);
            j += 3;
        }
        std::str::from_utf8(&bytes).ok()?;
        out.extend_from_slice(&bytes);
        i = j;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_decimal_matches_shortest() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..200_000 {
            let r = rnd();
            let d = (r % 10) as i32;
            let mag = 10f64.powi((rnd() % 12) as i32 - 3);
            let x = (rnd() % 1_000_000) as f64 / 10f64.powi(d) * mag
                + if i % 3 == 0 { 0.1 + 0.2 } else { 0.0 };
            if x <= 0.0 {
                continue;
            }
            let mut fast = String::new();
            let mut slow = String::new();
            write_shortest(&mut slow, x);
            if short_decimal(&mut fast, x) {
                assert_eq!(fast, slow, "x = {:e}", x);
            }
        }
    }

    #[test]
    fn number_formatting() {
        assert_eq!(num_to_string(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(num_to_string(1e21), "1e+21");
        assert_eq!(num_to_string(1e-7), "1e-7");
        assert_eq!(num_to_string(1.5e-7), "1.5e-7");
        assert_eq!(num_to_string(0.000001), "0.000001");
        assert_eq!(
            num_to_string(123456789012345680000.0),
            "123456789012345680000"
        );
        assert_eq!(num_to_string(-0.0), "0");
        assert_eq!(num_to_string(-2.5), "-2.5");
        assert_eq!(to_fixed(0.5, 0), "1");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(-0.0, 2), "0.00");
        assert_eq!(to_fixed(-1.5, 0), "-2");
        assert_eq!(to_fixed(9.995, 2), "9.99");
        assert_eq!(to_fixed(99.5, 0), "100");
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(2.5), 3.0);
        assert!(round(-0.2).is_sign_negative());
        assert_eq!(to_number(" 12 "), 12.0);
        assert_eq!(to_number("1."), 1.0);
        assert_eq!(to_number(".5e1"), 5.0);
        assert!(to_number("1e").is_nan());
        assert!(to_number("inf").is_nan());
        assert_eq!(to_number(""), 0.0);
        assert_eq!(parse_float("1.5px"), 1.5);
        assert_eq!(parse_float("-.5e2x"), -50.0);
        assert_eq!(parse_float("5.e"), 5.0);
        assert!(parse_float("px").is_nan());
        assert_eq!(decode_uri("a%20b%23").unwrap(), "a b%23");
        assert_eq!(encode_uri("a b#é"), "a%20b#%C3%A9");
    }
}

/// `Math.*` functions. V8 uses fdlibm ports; these route through one place so
/// the implementation can be swapped if last-ulp differences ever matter.
pub mod math {
    pub fn sin(x: f64) -> f64 {
        x.sin()
    }
    pub fn cos(x: f64) -> f64 {
        x.cos()
    }
    pub fn tan(x: f64) -> f64 {
        x.tan()
    }
    pub fn acos(x: f64) -> f64 {
        x.acos()
    }
    pub fn asin(x: f64) -> f64 {
        x.asin()
    }
    pub fn atan(x: f64) -> f64 {
        x.atan()
    }
    pub fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
    /// V8's Math.hypot for two arguments: scale by the max to avoid overflow.
    pub fn hypot(a: f64, b: f64) -> f64 {
        let (a, b) = (a.abs(), b.abs());
        if a.is_infinite() || b.is_infinite() {
            return f64::INFINITY;
        }
        if a.is_nan() || b.is_nan() {
            return f64::NAN;
        }
        let max = a.max(b);
        if max == 0.0 {
            return 0.0;
        }
        // Kahan summation of squares of scaled values, as in V8 (math.tq MathHypot)
        let mut sum = 0.0f64;
        let mut compensation = 0.0f64;
        for v in [a, b] {
            let n = v / max;
            let summand = n * n - compensation;
            let preliminary = sum + summand;
            compensation = (preliminary - sum) - summand;
            sum = preliminary;
        }
        sum.sqrt() * max
    }
}
