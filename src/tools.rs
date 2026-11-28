//! Port of svgo's lib/svgo/tools.js.

use crate::collections::{ATTRS_GROUPS, REFERENCES_PROPS};
use crate::js;
use crate::xast::{Doc, NodeId};

pub fn attrs_group(name: &str) -> &'static [&'static str] {
    ATTRS_GROUPS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
        .unwrap_or(&[])
}

/// `removeLeadingZero`.
pub fn remove_leading_zero(value: f64) -> String {
    let mut s = String::new();
    push_num(&mut s, value);
    s
}

/// Appends `removeLeadingZero(value)`.
pub fn push_num(out: &mut String, value: f64) {
    let start = out.len();
    js::write_num(out, value);
    if 0.0 < value && value < 1.0 && out.as_bytes()[start] == b'0' {
        out.remove(start);
    } else if -1.0 < value && value < 0.0 && out.as_bytes().get(start + 1) == Some(&b'0') {
        out.remove(start + 1);
    }
}

pub fn is_executable_url(value: &str) -> bool {
    let v: String = value
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let v = js::trim_start(&v).to_lowercase();
    if v.starts_with("javascript:") || v.starts_with("vbscript:") {
        return true;
    }
    if !v.starts_with("data:") {
        return false;
    }
    let rest = &v[5..];
    let Some(end) = rest.find([';', ',']) else {
        return false;
    };
    matches!(
        js::trim(&rest[..end]),
        "application/xhtml+xml" | "image/svg+xml" | "text/html"
    )
}

pub fn has_scripts(doc: &Doc, node: NodeId) -> bool {
    let name = doc.name(node);
    if name == "script" && doc.child_count(node) != 0 {
        return true;
    }
    let attrs = doc.attrs(node);
    if name == "a"
        && attrs
            .iter()
            .any(|(k, v)| (k == "href" || k.ends_with(":href")) && is_executable_url(v))
    {
        return true;
    }
    // every event attribute starts with "on"
    if !attrs.iter().any(|(k, _)| k.starts_with("on")) {
        return false;
    }
    for g in [
        "animationEvent",
        "documentEvent",
        "documentElementEvent",
        "globalEvent",
        "graphicalEvent",
    ] {
        if attrs_group(g).iter().any(|a| attrs.has(a)) {
            return true;
        }
    }
    false
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Matches of `/\burl\((["'])?#(.+?)\1\)/g`, returning (match start, match end, id).
pub fn url_references(body: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(off) = body[from..].find("url(") {
        let start = from + off;
        from = start + 1;
        if body[..start].chars().next_back().is_some_and(is_word) {
            continue;
        }
        let rest = &body[start + 4..];
        let (quote, after) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => (Some(q), &rest[1..]),
            _ => (None, rest),
        };
        let Some(inner) = after.strip_prefix('#') else {
            continue;
        };
        let inner_start = body.len() - inner.len();
        let mut found = None;
        for (i, c) in inner.char_indices() {
            if is_line_terminator(c) {
                break;
            }
            if i == 0 {
                continue;
            }
            let tail = &inner[i..];
            let ok = match quote {
                Some(q) => tail.starts_with(q) && tail[q.len_utf8()..].starts_with(')'),
                None => tail.starts_with(')'),
            };
            if ok {
                found = Some(i);
                break;
            }
        }
        if let Some(i) = found {
            let end = inner_start + i + quote.map_or(0, |q| q.len_utf8()) + 1;
            out.push((start, end, &inner[..i]));
            from = end;
        }
    }
    out
}

pub fn includes_url_reference(body: &str) -> bool {
    !url_references(body).is_empty()
}

/// `/var\s*\(\s*--/`
pub fn includes_css_var_reference(body: &str) -> bool {
    let mut from = 0;
    while let Some(off) = body[from..].find("var") {
        let start = from + off;
        from = start + 1;
        let rest = js::trim_start(&body[start + 3..]);
        if let Some(r) = rest.strip_prefix('(')
            && js::trim_start(r).starts_with("--")
        {
            return true;
        }
    }
    false
}

/// First match of `/(\w+)\.[a-zA-Z]/`.
pub fn begin_reference(value: &str) -> Option<&str> {
    let b = value.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if is_word(b[i] as char) {
            let s = i;
            while i < b.len() && is_word(b[i] as char) {
                i += 1;
            }
            if i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_alphabetic() {
                return Some(&value[s..i]);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// svgo `findReferences`; Err where `decodeURI` would throw (svgo crashes).
pub fn find_references(attribute: &str, value: &str) -> Result<Vec<String>, String> {
    let mut results: Vec<&str> = Vec::new();
    if REFERENCES_PROPS.contains(&attribute) {
        for (_, _, id) in url_references(value) {
            results.push(id);
        }
    }
    if (attribute == "href" || attribute.ends_with(":href"))
        && let Some(rest) = value.strip_prefix('#')
        && !rest.is_empty()
        && !rest.contains(is_line_terminator)
    {
        results.push(rest);
    }
    if attribute == "begin"
        && let Some(id) = begin_reference(value)
    {
        results.push(id);
    }
    results
        .into_iter()
        .map(|b| js::decode_uri(b).ok_or_else(|| "URI malformed".to_string()))
        .collect()
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn encode_svg_datauri(s: &str, kind: &str) -> String {
    match kind {
        "enc" => format!("data:image/svg+xml,{}", encode_uri_component(s)),
        "unenc" => format!("data:image/svg+xml,{}", s),
        _ => format!("data:image/svg+xml;base64,{}", base64(s.as_bytes())),
    }
}
