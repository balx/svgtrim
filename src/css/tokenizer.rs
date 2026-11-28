//! Port of css-tree's tokenizer (CSS Syntax Level 3), on UTF-8 byte offsets.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum T {
    Eof = 0,
    Ident = 1,
    Function = 2,
    AtKeyword = 3,
    Hash = 4,
    String = 5,
    BadString = 6,
    Url = 7,
    BadUrl = 8,
    Delim = 9,
    Number = 10,
    Percentage = 11,
    Dimension = 12,
    WhiteSpace = 13,
    Cdo = 14,
    Cdc = 15,
    Colon = 16,
    Semicolon = 17,
    Comma = 18,
    LeftSquare = 19,
    RightSquare = 20,
    LeftParen = 21,
    RightParen = 22,
    LeftCurly = 23,
    RightCurly = 24,
    Comment = 25,
}

pub fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}
pub fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}
pub fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c >= 0x80 || c == b'_'
}
pub fn is_name(c: u8) -> bool {
    is_name_start(c) || is_digit(c) || c == b'-'
}
pub fn is_non_printable(c: u8) -> bool {
    c <= 8 || c == 0x0b || (0x0e..=0x1f).contains(&c) || c == 0x7f
}
pub fn is_newline(c: u8) -> bool {
    c == b'\n' || c == b'\r' || c == 0x0c
}
pub fn is_ws(c: u8) -> bool {
    is_newline(c) || c == b' ' || c == b'\t'
}
pub fn is_valid_escape(first: u8, second: u8) -> bool {
    first == b'\\' && !is_newline(second) && second != 0
}
pub fn is_identifier_start(a: u8, b: u8, c: u8) -> bool {
    if a == b'-' {
        return is_name_start(b) || b == b'-' || is_valid_escape(b, c);
    }
    if is_name_start(a) {
        return true;
    }
    if a == b'\\' {
        return is_valid_escape(a, b);
    }
    false
}
pub fn is_number_start(a: u8, b: u8, c: u8) -> bool {
    if a == b'+' || a == b'-' {
        return is_digit(b) || (b == b'.' && is_digit(c));
    }
    if a == b'.' {
        return is_digit(b);
    }
    is_digit(a)
}

#[inline]
pub fn at(s: &[u8], i: usize) -> u8 {
    if i < s.len() { s[i] } else { 0 }
}

pub fn newline_len(s: &[u8], i: usize, c: u8) -> usize {
    if c == b'\r' && at(s, i + 1) == b'\n' {
        2
    } else {
        1
    }
}

pub fn cmp_str(s: &[u8], start: usize, end: usize, reference: &str) -> bool {
    if end < start || end - start != reference.len() || end > s.len() {
        return false;
    }
    s[start..end]
        .iter()
        .zip(reference.bytes())
        .all(|(a, b)| a.to_ascii_lowercase() == b)
}

pub fn find_ws_end(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_ws(s[i]) {
        i += 1;
    }
    i
}

fn find_decimal_end(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_digit(s[i]) {
        i += 1;
    }
    i
}

pub fn consume_escaped(s: &[u8], mut i: usize) -> usize {
    i += 2;
    if is_hex(at(s, i - 1)) {
        let max = s.len().min(i + 5);
        while i < max && is_hex(at(s, i)) {
            i += 1;
        }
        let c = at(s, i);
        if is_ws(c) {
            i += newline_len(s, i, c);
        }
    }
    i
}

pub fn consume_name(s: &[u8], mut i: usize) -> usize {
    while i < s.len() {
        let c = s[i];
        if is_name(c) {
            i += 1;
            continue;
        }
        if is_valid_escape(c, at(s, i + 1)) {
            i = consume_escaped(s, i);
            continue;
        }
        break;
    }
    i
}

pub fn consume_number(s: &[u8], mut i: usize) -> usize {
    let mut c = at(s, i);
    if c == b'+' || c == b'-' {
        i += 1;
        c = at(s, i);
    }
    if is_digit(c) {
        i = find_decimal_end(s, i + 1);
        c = at(s, i);
    }
    if c == b'.' && is_digit(at(s, i + 1)) {
        i += 2;
        i = find_decimal_end(s, i);
    }
    if at(s, i).eq_ignore_ascii_case(&b'e') {
        let mut sign = 0;
        c = at(s, i + 1);
        if c == b'-' || c == b'+' {
            sign = 1;
            c = at(s, i + 2);
        }
        if is_digit(c) {
            i = find_decimal_end(s, i + 1 + sign + 1);
        }
    }
    i
}

fn consume_bad_url_remnants(s: &[u8], mut i: usize) -> usize {
    while i < s.len() {
        let c = s[i];
        if c == b')' {
            i += 1;
            break;
        }
        if is_valid_escape(c, at(s, i + 1)) {
            i = consume_escaped(s, i);
        }
        i += 1;
    }
    i.min(s.len())
}

/// Tokenize into (type, start, end) triples.
pub fn tokenize(src: &str) -> Vec<(T, usize, usize)> {
    let s = src.as_bytes();
    let len = s.len();
    let mut out = Vec::new();
    let mut start = if src.starts_with('\u{feff}') { 3 } else { 0 };
    let mut i = start;
    while i < len {
        let c = s[i];
        let ty;
        match c {
            _ if is_ws(c) => {
                ty = T::WhiteSpace;
                i = find_ws_end(s, i + 1);
            }
            b'"' | b'\'' => {
                let (t, e) = consume_string(s, i);
                ty = t;
                i = e;
            }
            b'#' => {
                if is_name(at(s, i + 1)) || is_valid_escape(at(s, i + 1), at(s, i + 2)) {
                    ty = T::Hash;
                    i = consume_name(s, i + 1);
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b'(' => {
                ty = T::LeftParen;
                i += 1;
            }
            b')' => {
                ty = T::RightParen;
                i += 1;
            }
            b'+' | b'.' => {
                if is_number_start(c, at(s, i + 1), at(s, i + 2)) {
                    (ty, i) = consume_numeric(s, i);
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b',' => {
                ty = T::Comma;
                i += 1;
            }
            b'-' => {
                if is_number_start(c, at(s, i + 1), at(s, i + 2)) {
                    (ty, i) = consume_numeric(s, i);
                } else if at(s, i + 1) == b'-' && at(s, i + 2) == b'>' {
                    ty = T::Cdc;
                    i += 3;
                } else if is_identifier_start(c, at(s, i + 1), at(s, i + 2)) {
                    (ty, i) = consume_ident_like(s, i);
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b'/' => {
                if at(s, i + 1) == b'*' {
                    ty = T::Comment;
                    i = match src[i + 2..].find("*/") {
                        Some(p) => i + 2 + p + 2,
                        None => len,
                    };
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b':' => {
                ty = T::Colon;
                i += 1;
            }
            b';' => {
                ty = T::Semicolon;
                i += 1;
            }
            b'<' => {
                if at(s, i + 1) == b'!' && at(s, i + 2) == b'-' && at(s, i + 3) == b'-' {
                    ty = T::Cdo;
                    i += 4;
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b'@' => {
                if is_identifier_start(at(s, i + 1), at(s, i + 2), at(s, i + 3)) {
                    ty = T::AtKeyword;
                    i = consume_name(s, i + 1);
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b'[' => {
                ty = T::LeftSquare;
                i += 1;
            }
            b'\\' => {
                if is_valid_escape(c, at(s, i + 1)) {
                    (ty, i) = consume_ident_like(s, i);
                } else {
                    ty = T::Delim;
                    i += 1;
                }
            }
            b']' => {
                ty = T::RightSquare;
                i += 1;
            }
            b'{' => {
                ty = T::LeftCurly;
                i += 1;
            }
            b'}' => {
                ty = T::RightCurly;
                i += 1;
            }
            _ if is_digit(c) => {
                (ty, i) = consume_numeric(s, i);
            }
            _ if is_name_start(c) => {
                (ty, i) = consume_ident_like(s, i);
            }
            _ => {
                ty = T::Delim;
                // keep whole UTF-8 chars together (JS works on code units)
                i += 1;
                while i < len && (s[i] & 0xc0) == 0x80 {
                    i += 1;
                }
            }
        }
        out.push((ty, start, i));
        start = i;
    }
    out
}

fn consume_numeric(s: &[u8], i: usize) -> (T, usize) {
    let i = consume_number(s, i);
    if is_identifier_start(at(s, i), at(s, i + 1), at(s, i + 2)) {
        return (T::Dimension, consume_name(s, i));
    }
    if at(s, i) == b'%' {
        return (T::Percentage, i + 1);
    }
    (T::Number, i)
}

fn consume_ident_like(s: &[u8], start: usize) -> (T, usize) {
    let mut i = consume_name(s, start);
    if cmp_str(s, start, i, "url") && at(s, i) == b'(' {
        i = find_ws_end(s, i + 1);
        if at(s, i) == b'"' || at(s, i) == b'\'' {
            return (T::Function, start + 4);
        }
        return consume_url(s, i);
    }
    if at(s, i) == b'(' {
        return (T::Function, i + 1);
    }
    (T::Ident, i)
}

fn consume_string(s: &[u8], mut i: usize) -> (T, usize) {
    let end = s[i];
    i += 1;
    while i < s.len() {
        let c = s[i];
        if c == end {
            return (T::String, i + 1);
        }
        if is_newline(c) {
            return (T::BadString, i + newline_len(s, i, c));
        }
        if c == b'\\' {
            if i == s.len() - 1 {
                i += 1;
                continue;
            }
            let next = at(s, i + 1);
            if is_newline(next) {
                i += newline_len(s, i + 1, next);
            } else if is_valid_escape(c, next) {
                i = consume_escaped(s, i) - 1;
            }
        }
        i += 1;
    }
    (T::String, i)
}

fn consume_url(s: &[u8], mut i: usize) -> (T, usize) {
    i = find_ws_end(s, i);
    while i < s.len() {
        let c = s[i];
        match c {
            b')' => return (T::Url, i + 1),
            _ if is_ws(c) => {
                i = find_ws_end(s, i);
                if at(s, i) == b')' || i >= s.len() {
                    if i < s.len() {
                        i += 1;
                    }
                    return (T::Url, i);
                }
                return (T::BadUrl, consume_bad_url_remnants(s, i));
            }
            b'"' | b'\'' | b'(' => return (T::BadUrl, consume_bad_url_remnants(s, i)),
            _ if is_non_printable(c) => return (T::BadUrl, consume_bad_url_remnants(s, i)),
            b'\\' => {
                if is_valid_escape(c, at(s, i + 1)) {
                    i = consume_escaped(s, i);
                    continue;
                }
                return (T::BadUrl, consume_bad_url_remnants(s, i));
            }
            _ => i += 1,
        }
    }
    (T::Url, i)
}

fn decode_escaped(escaped: &str) -> String {
    let b = escaped.as_bytes();
    if escaped.chars().count() == 1 && !is_hex(b[0]) {
        return escaped.to_string();
    }
    let hex: String = escaped
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    let mut code = u32::from_str_radix(&hex, 16).unwrap_or(0);
    if code == 0 || (0xd800..=0xdfff).contains(&code) || code > 0x10ffff {
        code = 0xfffd;
    }
    char::from_u32(code).unwrap_or('\u{fffd}').to_string()
}

/// css-tree utils/string.js `decode`.
pub fn decode_string(str: &str) -> String {
    let s = str.as_bytes();
    let len = s.len();
    if len == 0 {
        return String::new();
    }
    let first = s[0];
    let start = if first == b'"' || first == b'\'' {
        1
    } else {
        0
    };
    let end: isize = if start == 1 && len > 1 && s[len - 1] == first {
        len as isize - 2
    } else {
        len as isize - 1
    };
    decode_range(str, start, end)
}

fn decode_range(str: &str, start: usize, end: isize) -> String {
    let s = str.as_bytes();
    let len = s.len();
    let mut out: Vec<u8> = Vec::new();
    let mut i = start as isize;
    while i <= end {
        let iu = i as usize;
        let code = s[iu];
        if code == b'\\' {
            if i == end {
                if iu != len - 1 {
                    out = s[iu + 1..].to_vec();
                }
                break;
            }
            i += 1;
            let iu = i as usize;
            let c2 = s[iu];
            if is_valid_escape(b'\\', c2) {
                let esc_start = iu - 1;
                let esc_end = consume_escaped(s, esc_start);
                out.extend_from_slice(decode_escaped(&str[esc_start + 1..esc_end]).as_bytes());
                i = esc_end as isize - 1;
            } else if c2 == b'\r' && at(s, iu + 1) == b'\n' {
                i += 1;
            }
        } else {
            out.push(code);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// css-tree utils/string.js `encode`.
pub fn encode_string(s: &str, apostrophe: bool) -> String {
    let quote = if apostrophe { '\'' } else { '"' };
    let mut out = String::new();
    out.push(quote);
    let mut ws_before_hex = false;
    for ch in s.chars() {
        let code = ch as u32;
        if code == 0 {
            out.push('\u{fffd}');
            continue;
        }
        if code <= 0x1f || code == 0x7f {
            out.push_str(&format!("\\{:x}", code));
            ws_before_hex = true;
            continue;
        }
        if ch == quote || ch == '\\' {
            out.push('\\');
            out.push(ch);
            ws_before_hex = false;
        } else {
            if ws_before_hex
                && (ch.is_ascii_hexdigit() || matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
            {
                out.push(' ');
            }
            out.push(ch);
            ws_before_hex = false;
        }
    }
    out.push(quote);
    out
}

/// css-tree utils/url.js `decode`.
pub fn decode_url(str: &str) -> String {
    let s = str.as_bytes();
    let len = s.len();
    let mut start = 4usize;
    let mut end: isize = if len > 0 && s[len - 1] == b')' {
        len as isize - 2
    } else {
        len as isize - 1
    };
    while (start as isize) < end && is_ws(s[start]) {
        start += 1;
    }
    while (start as isize) < end && is_ws(s[end as usize]) {
        end -= 1;
    }
    decode_range(str, start, end)
}

/// css-tree utils/url.js `encode`.
pub fn encode_url(s: &str) -> String {
    let mut out = String::from("url(");
    let mut ws_before_hex = false;
    for ch in s.chars() {
        let code = ch as u32;
        if code == 0 {
            out.push('\u{fffd}');
            continue;
        }
        if code <= 0x1f || code == 0x7f {
            out.push_str(&format!("\\{:x}", code));
            ws_before_hex = true;
            continue;
        }
        if matches!(ch, ' ' | '\\' | '"' | '\'' | '(' | ')') {
            out.push('\\');
            out.push(ch);
            ws_before_hex = false;
        } else {
            if ws_before_hex && ch.is_ascii_hexdigit() {
                out.push(' ');
            }
            out.push(ch);
            ws_before_hex = false;
        }
    }
    out.push(')');
    out
}
