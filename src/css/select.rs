//! Selector parsing (css-what 7) and matching (css-select 6, xmlMode) on the
//! XAST document.

use crate::xast::{Doc, NodeId, ROOT};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Exists,
    Equals,
    Element,
    Start,
    End,
    Any,
    Not,
    Hyphen,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Tag(String),
    Universal,
    Attribute {
        name: String,
        action: Action,
        value: String,
        ignore_case: Option<bool>,
        namespace: Option<String>,
    },
    Pseudo {
        name: String,
        data: PseudoData,
    },
    PseudoElement(String),
    Descendant,
    Child,
    Parent,
    Sibling,
    Adjacent,
    ColumnCombinator,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PseudoData {
    None,
    Str(String),
    Sel(Vec<Vec<Tok>>),
}

impl Tok {
    pub fn is_traversal(&self) -> bool {
        matches!(
            self,
            Tok::Descendant
                | Tok::Child
                | Tok::Parent
                | Tok::Sibling
                | Tok::Adjacent
                | Tok::ColumnCombinator
        )
    }
}

pub type Selector = Vec<Vec<Tok>>;

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')
}

/// Length of a `reName` match: `^[^#\\]?(?:\\(?:[\da-f]{1,6}\s?|.)|[\w°-￿-])+`
fn name_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let unit = |i: usize| -> Option<usize> {
        // one repetition starting at i; returns new index
        if i >= b.len() {
            return None;
        }
        if b[i] == b'\\' {
            let mut j = i + 1;
            let hs = j;
            while j < b.len() && j - hs < 6 && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > hs {
                if j < b.len() && (is_ws(b[j]) || b[j] == 0x0b) {
                    j += 1;
                }
                return Some(j);
            }
            // `.` matches any char except line terminators
            let c = s[i + 1..].chars().next()?;
            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                return None;
            }
            return Some(i + 1 + c.len_utf8());
        }
        let c = s[i..].chars().next()?;
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' || ('\u{b0}'..='\u{ffff}').contains(&c)
        {
            return Some(i + c.len_utf8());
        }
        None
    };
    // optional leading [^#\\] (backtracking: try with it first, then without)
    let try_from = |start: usize| -> Option<usize> {
        let mut i = start;
        let mut n = 0;
        while let Some(j) = unit(i) {
            i = j;
            n += 1;
        }
        if n > 0 { Some(i) } else { None }
    };
    if let Some(c) = s.chars().next()
        && c != '#'
        && c != '\\'
        && !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
        && let Some(e) = try_from(c.len_utf8())
    {
        return Some(e);
    }
    try_from(0)
}

/// css-what `unescapeCSS`.
fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let rest = &s[i + 1..];
        let hex: String = rest
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .take(6)
            .collect();
        if !hex.is_empty() {
            let mut consumed = hex.len();
            let ws = rest[consumed..]
                .chars()
                .next()
                .filter(|c| crate::js::is_space(*c));
            if let Some(w) = ws {
                consumed += w.len_utf8();
            }
            let code = u32::from_str_radix(&hex, 16).unwrap();
            match char::from_u32(code) {
                Some(ch) => out.push(ch),
                None => out.push('\u{fffd}'),
            }
            for _ in 0..rest[..consumed].chars().count() {
                it.next();
            }
        } else if let Some(nc) = rest.chars().next() {
            it.next();
            if crate::js::is_space(nc) {
                // escapedWhitespace: kept as the whitespace char
                out.push(nc);
            } else {
                out.push(nc);
            }
        }
    }
    out
}

pub fn parse(selector: &str) -> Result<Selector, String> {
    let mut subselects = Vec::new();
    let end = parse_selector(&mut subselects, selector, 0)?;
    if end < selector.len() {
        return Err(format!("Unmatched selector: {}", &selector[end..]));
    }
    Ok(subselects)
}

fn parse_selector(subselects: &mut Selector, sel: &str, mut idx: usize) -> Result<usize, String> {
    let b = sel.as_bytes();
    let mut tokens: Vec<Tok> = Vec::new();
    let strip = |idx: &mut usize, off: usize| {
        *idx += off;
        while *idx < b.len() && is_ws(b[*idx]) {
            *idx += 1;
        }
    };
    let get_name = |idx: &mut usize, off: usize| -> Result<String, String> {
        let start = *idx + off;
        let n = name_len(sel.get(start..).unwrap_or(""))
            .ok_or_else(|| format!("Expected name, found {}", &sel[*idx..]))?;
        *idx = start + n;
        Ok(unescape(&sel[start..start + n]))
    };
    fn add_traversal(tokens: &mut Vec<Tok>, t: Tok) -> Result<(), String> {
        if tokens.last() == Some(&Tok::Descendant) {
            *tokens.last_mut().unwrap() = t;
            return Ok(());
        }
        if tokens.last().is_some_and(|l| l.is_traversal()) {
            return Err("Did not expect successive traversals.".into());
        }
        tokens.push(t);
        Ok(())
    }
    fn finalize(tokens: &mut Vec<Tok>, subselects: &mut Selector) -> Result<(), String> {
        if tokens.last() == Some(&Tok::Descendant) {
            tokens.pop();
        }
        if tokens.is_empty() {
            return Err("Empty sub-selector".into());
        }
        subselects.push(std::mem::take(tokens));
        Ok(())
    }
    strip(&mut idx, 0);
    if idx == b.len() {
        return Ok(idx);
    }
    'outer: while idx < b.len() {
        let c = b[idx];
        match c {
            _ if is_ws(c) => {
                if tokens.is_empty() || tokens[0] != Tok::Descendant {
                    if tokens.last().is_some_and(|l| l.is_traversal()) {
                        return Err("Did not expect successive traversals.".into());
                    }
                    tokens.push(Tok::Descendant);
                }
                strip(&mut idx, 1);
            }
            b'>' => {
                add_traversal(&mut tokens, Tok::Child)?;
                strip(&mut idx, 1);
            }
            b'<' => {
                add_traversal(&mut tokens, Tok::Parent)?;
                strip(&mut idx, 1);
            }
            b'~' => {
                add_traversal(&mut tokens, Tok::Sibling)?;
                strip(&mut idx, 1);
            }
            b'+' => {
                add_traversal(&mut tokens, Tok::Adjacent)?;
                strip(&mut idx, 1);
            }
            b'.' | b'#' => {
                let value = get_name(&mut idx, 1)?;
                let (name, action) = if c == b'.' {
                    ("class", Action::Element)
                } else {
                    ("id", Action::Equals)
                };
                tokens.push(Tok::Attribute {
                    name: name.into(),
                    action,
                    value,
                    ignore_case: None,
                    namespace: None,
                });
            }
            b'[' => {
                strip(&mut idx, 1);
                let mut namespace = None;
                let name;
                if b.get(idx) == Some(&b'|') {
                    name = get_name(&mut idx, 1)?;
                } else if sel[idx..].starts_with("*|") {
                    namespace = Some("*".to_string());
                    name = get_name(&mut idx, 2)?;
                } else {
                    let n = get_name(&mut idx, 0)?;
                    if b.get(idx) == Some(&b'|') && b.get(idx + 1) != Some(&b'=') {
                        namespace = Some(n);
                        name = get_name(&mut idx, 1)?;
                    } else {
                        name = n;
                    }
                }
                strip(&mut idx, 0);
                let mut action = Action::Exists;
                let possible = match b.get(idx) {
                    Some(b'~') => Some(Action::Element),
                    Some(b'^') => Some(Action::Start),
                    Some(b'$') => Some(Action::End),
                    Some(b'*') => Some(Action::Any),
                    Some(b'!') => Some(Action::Not),
                    Some(b'|') => Some(Action::Hyphen),
                    _ => None,
                };
                if let Some(a) = possible {
                    action = a;
                    if b.get(idx + 1) != Some(&b'=') {
                        return Err("Expected `=`".into());
                    }
                    strip(&mut idx, 2);
                } else if b.get(idx) == Some(&b'=') {
                    action = Action::Equals;
                    strip(&mut idx, 1);
                }
                let mut value = String::new();
                let mut ignore_case = None;
                if action != Action::Exists {
                    if matches!(b.get(idx), Some(b'"') | Some(b'\'')) {
                        let q = b[idx];
                        idx += 1;
                        let start = idx;
                        while idx < b.len() && b[idx] != q {
                            idx += if b[idx] == b'\\' { 2 } else { 1 };
                        }
                        if b.get(idx) != Some(&q) {
                            return Err("Attribute value didn't end".into());
                        }
                        value = unescape(&sel[start..idx]);
                        idx += 1;
                    } else {
                        let start = idx;
                        while idx < b.len() && !is_ws(b[idx]) && b[idx] != b']' {
                            idx += if b[idx] == b'\\' { 2 } else { 1 };
                        }
                        idx = idx.min(b.len());
                        value = unescape(&sel[start..idx]);
                    }
                    strip(&mut idx, 0);
                    match b.get(idx).map(|c| c | 0x20) {
                        Some(b'i') => {
                            ignore_case = Some(true);
                            strip(&mut idx, 1);
                        }
                        Some(b's') => {
                            ignore_case = Some(false);
                            strip(&mut idx, 1);
                        }
                        _ => {}
                    }
                }
                if b.get(idx) != Some(&b']') {
                    return Err("Attribute selector didn't terminate".into());
                }
                idx += 1;
                tokens.push(Tok::Attribute {
                    name,
                    action,
                    value,
                    ignore_case,
                    namespace,
                });
            }
            b':' => {
                if b.get(idx + 1) == Some(&b':') {
                    let name = get_name(&mut idx, 2)?.to_lowercase();
                    if b.get(idx) == Some(&b'(') {
                        read_paren(sel, &mut idx)?;
                    }
                    tokens.push(Tok::PseudoElement(name));
                    continue;
                }
                let name = get_name(&mut idx, 1)?.to_lowercase();
                if matches!(
                    name.as_str(),
                    "before" | "after" | "first-line" | "first-letter"
                ) {
                    tokens.push(Tok::PseudoElement(name));
                    continue;
                }
                let mut data = PseudoData::None;
                if b.get(idx) == Some(&b'(') {
                    if matches!(
                        name.as_str(),
                        "has" | "not" | "matches" | "is" | "where" | "host" | "host-context"
                    ) {
                        if matches!(b.get(idx + 1), Some(b'"') | Some(b'\'')) {
                            return Err(format!("Pseudo-selector {} cannot be quoted", name));
                        }
                        let mut sub = Vec::new();
                        idx = parse_selector(&mut sub, sel, idx + 1)?;
                        if b.get(idx) != Some(&b')') {
                            return Err(format!("Missing closing parenthesis in :{}", name));
                        }
                        idx += 1;
                        data = PseudoData::Sel(sub);
                    } else {
                        let mut d = read_paren(sel, &mut idx)?;
                        if name == "contains" || name == "icontains" {
                            let db = d.as_bytes();
                            if db.len() >= 2
                                && db[0] == db[db.len() - 1]
                                && (db[0] == b'"' || db[0] == b'\'')
                            {
                                d = d[1..d.len() - 1].to_string();
                            }
                        }
                        data = PseudoData::Str(unescape(&d));
                    }
                }
                tokens.push(Tok::Pseudo { name, data });
            }
            b',' => {
                finalize(&mut tokens, subselects)?;
                strip(&mut idx, 1);
            }
            _ => {
                if sel[idx..].starts_with("/*") {
                    let end = sel[idx + 2..]
                        .find("*/")
                        .ok_or("Comment was not terminated")?;
                    idx = idx + 2 + end + 2;
                    if tokens.is_empty() {
                        strip(&mut idx, 0);
                    }
                    continue;
                }
                let mut name;
                if c == b'*' {
                    idx += 1;
                    name = "*".to_string();
                } else if c == b'|' {
                    name = String::new();
                    if b.get(idx + 1) == Some(&b'|') {
                        add_traversal(&mut tokens, Tok::ColumnCombinator)?;
                        strip(&mut idx, 2);
                        continue;
                    }
                } else if name_len(&sel[idx..]).is_some() {
                    name = get_name(&mut idx, 0)?;
                } else {
                    break 'outer;
                }
                let mut namespace = None;
                if b.get(idx) == Some(&b'|') && b.get(idx + 1) != Some(&b'|') {
                    namespace = Some(name.clone());
                    if b.get(idx + 1) == Some(&b'*') {
                        name = "*".into();
                        idx += 2;
                    } else {
                        name = get_name(&mut idx, 1)?;
                    }
                }
                if name == "*" {
                    tokens.push(Tok::Universal);
                } else {
                    if namespace.is_some() {
                        // css-select rejects namespaced tags
                        tokens.push(Tok::Pseudo {
                            name: "\u{0}namespaced".into(),
                            data: PseudoData::None,
                        });
                    }
                    tokens.push(Tok::Tag(name));
                }
            }
        }
    }
    finalize(&mut tokens, subselects)?;
    Ok(idx)
}

fn read_paren(sel: &str, idx: &mut usize) -> Result<String, String> {
    let b = sel.as_bytes();
    *idx += 1;
    let start = *idx;
    let mut counter = 1;
    while *idx < b.len() {
        match b[*idx] {
            b'\\' => *idx += 1,
            b'(' => counter += 1,
            b')' => {
                counter -= 1;
                if counter == 0 {
                    let v = unescape(&sel[start..*idx]);
                    *idx += 1;
                    return Ok(v);
                }
            }
            _ => {}
        }
        *idx += 1;
    }
    Err("Parenthesis not matched".into())
}

// ---------------- matching ----------------

pub struct Ctx<'a> {
    pub doc: &'a Doc,
    pub parents: Option<&'a [Option<NodeId>]>,
    /// what `:scope` (implicitly prepended to selectors starting with a
    /// combinator) matches: None = `:root` (css-select `is`), Some(ROOT) =
    /// nothing (querying from the document), Some(el) = that element
    pub scope: Option<NodeId>,
}

impl Ctx<'_> {
    fn parent(&self, id: NodeId) -> Option<NodeId> {
        match self.parents {
            Some(p) => p.get(id).copied().flatten(),
            None => self.doc.nodes[id].parent,
        }
    }
    fn element_parent(&self, id: NodeId) -> Option<NodeId> {
        self.parent(id).filter(|&p| self.doc.is_element(p))
    }
    fn siblings(&self, id: NodeId) -> &[NodeId] {
        match self.parent(id) {
            Some(p) => self.doc.children(p),
            None => &[],
        }
    }
}

/// Validate selector compiles under css-select (unsupported features error).
pub fn check(sel: &Selector) -> Result<(), String> {
    for compound in sel {
        for t in compound {
            match t {
                Tok::PseudoElement(_) => {
                    return Err("Pseudo-elements are not supported by css-select".into());
                }
                Tok::ColumnCombinator => {
                    return Err("Column combinators are not yet supported by css-select".into());
                }
                Tok::Attribute {
                    namespace: Some(_), ..
                } => return Err("Namespaced attributes".into()),
                Tok::Pseudo { name, data } => match data {
                    PseudoData::Sel(s) => {
                        if !matches!(name.as_str(), "is" | "matches" | "where" | "not" | "has") {
                            return Err(format!("Unknown pseudo-class :{}", name));
                        }
                        check(s)?;
                    }
                    PseudoData::Str(d) => {
                        if name.starts_with("nth-") {
                            nth_parse(d)?;
                        } else if !matches!(name.as_str(), "contains" | "icontains") {
                            return Err(format!("Unknown pseudo-class :{}", name));
                        }
                    }
                    PseudoData::None => {
                        if !matches!(
                            name.as_str(),
                            "root"
                                | "empty"
                                | "first-child"
                                | "last-child"
                                | "only-child"
                                | "first-of-type"
                                | "last-of-type"
                                | "only-of-type"
                                | "scope"
                        ) {
                            return Err(format!("Unknown pseudo-class :{}", name));
                        }
                    }
                },
                _ => {}
            }
        }
    }
    Ok(())
}

fn nth_parse(formula: &str) -> Result<(i64, i64), String> {
    let f = formula.trim().to_lowercase();
    if f == "even" {
        return Ok((2, 0));
    }
    if f == "odd" {
        return Ok((2, 1));
    }
    let b = f.as_bytes();
    let mut i = 0;
    let read_sign = |i: &mut usize| -> i64 {
        if b.get(*i) == Some(&b'-') {
            *i += 1;
            return -1;
        }
        if b.get(*i) == Some(&b'+') {
            *i += 1;
        }
        1
    };
    let read_num = |i: &mut usize| -> Option<i64> {
        let s = *i;
        let mut v = 0i64;
        while *i < b.len() && b[*i].is_ascii_digit() {
            v = v * 10 + (b[*i] - b'0') as i64;
            *i += 1;
        }
        if *i == s { None } else { Some(v) }
    };
    let mut a = 0;
    let mut sign = read_sign(&mut i);
    let mut number = read_num(&mut i);
    if b.get(i) == Some(&b'n') {
        i += 1;
        a = sign * number.unwrap_or(1);
        while i < b.len() && is_ws(b[i]) {
            i += 1;
        }
        if i < b.len() {
            sign = read_sign(&mut i);
            while i < b.len() && is_ws(b[i]) {
                i += 1;
            }
            number = read_num(&mut i);
        } else {
            sign = 0;
            number = Some(0);
        }
    }
    match number {
        Some(n) if i >= b.len() => Ok((a, sign * n)),
        _ => Err(format!("n-th rule couldn't be parsed ('{}')", f)),
    }
}

fn nth_check(a: i64, b: i64, pos: i64) -> bool {
    // nth-check compile semantics: position index is 0-based in css-select
    let b = b - 1;
    if b < 0 && a <= 0 {
        return false;
    }
    if a == -1 {
        return pos <= b;
    }
    if a == 0 {
        return pos == b;
    }
    if a == 1 {
        return if b < 0 { true } else { pos >= b };
    }
    let abs_a = a.abs();
    let bmod = ((b % abs_a) + abs_a) % abs_a;
    if a > 1 {
        pos >= b && pos % abs_a == bmod
    } else {
        pos <= b && pos % abs_a == bmod
    }
}

fn attr_match(
    ctx: &Ctx,
    el: NodeId,
    name: &str,
    action: &Action,
    value: &str,
    ignore_case: Option<bool>,
) -> bool {
    let attr = ctx.doc.attr(el, name);
    let ic = ignore_case.unwrap_or(false);
    let lc = |s: &str| s.to_lowercase();
    match action {
        Action::Exists => ctx.doc.has_attr(el, name),
        Action::Equals => attr.is_some_and(|a| if ic { lc(a) == lc(value) } else { a == value }),
        Action::Hyphen => attr.is_some_and(|a| {
            let len = value.len();
            (a.len() == len || a.as_bytes().get(len) == Some(&b'-'))
                && a.get(..len)
                    .is_some_and(|p| if ic { lc(p) == lc(value) } else { p == value })
        }),
        Action::Element => {
            if value.chars().any(crate::js::is_space) {
                return false;
            }
            attr.is_some_and(|a| {
                let (a2, v2) = if ic {
                    (lc(a), lc(value))
                } else {
                    (a.to_string(), value.to_string())
                };
                a2.split(crate::js::is_space).any(|w| w == v2)
            })
        }
        Action::Start => {
            !value.is_empty()
                && attr.is_some_and(|a| {
                    if ic {
                        lc(a).starts_with(&lc(value))
                    } else {
                        a.starts_with(value)
                    }
                })
        }
        Action::End => {
            !value.is_empty()
                && attr.is_some_and(|a| {
                    if ic {
                        lc(a).ends_with(&lc(value))
                    } else {
                        a.ends_with(value)
                    }
                })
        }
        Action::Any => {
            !value.is_empty()
                && attr.is_some_and(|a| {
                    if ic {
                        lc(a).contains(&lc(value))
                    } else {
                        a.contains(value)
                    }
                })
        }
        Action::Not => {
            if value.is_empty() {
                attr.is_some_and(|a| !a.is_empty())
            } else {
                !attr.is_some_and(|a| if ic { lc(a) == lc(value) } else { a == value })
            }
        }
    }
}

fn simple_match(ctx: &Ctx, el: NodeId, t: &Tok) -> bool {
    let doc = ctx.doc;
    match t {
        Tok::Tag(n) => doc.name(el) == n,
        Tok::Universal => true,
        Tok::Attribute {
            name,
            action,
            value,
            ignore_case,
            ..
        } => attr_match(ctx, el, name, action, value, *ignore_case),
        Tok::Pseudo { name, data } => match (name.as_str(), data) {
            ("not", PseudoData::Sel(s)) => !matches_any(ctx, el, s),
            ("is" | "matches" | "where", PseudoData::Sel(s)) => matches_any(ctx, el, s),
            ("has", PseudoData::Sel(s)) => has(ctx, el, s),
            ("root", _) => ctx.element_parent(el).is_none(),
            ("scope", _) => match ctx.scope {
                None => ctx.element_parent(el).is_none(),
                Some(s) => s != ROOT && s == el,
            },
            ("empty", _) => doc.children(el).iter().all(|&c| {
                !doc.is_element(c)
                    && doc
                        .text_value(c)
                        .unwrap_or("")
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            }),
            ("first-child", _) => {
                ctx.siblings(el).iter().find(|&&s| doc.is_element(s)) == Some(&el)
            }
            ("last-child", _) => {
                for &s in ctx.siblings(el).iter().rev() {
                    if s == el {
                        return true;
                    }
                    if doc.is_element(s) {
                        break;
                    }
                }
                false
            }
            ("only-child", _) => ctx
                .siblings(el)
                .iter()
                .all(|&s| s == el || !doc.is_element(s)),
            ("first-of-type", _) | ("last-of-type", _) => {
                let sib = ctx.siblings(el);
                let it: Box<dyn Iterator<Item = &NodeId>> = if name == "first-of-type" {
                    Box::new(sib.iter())
                } else {
                    Box::new(sib.iter().rev())
                };
                for &s in it {
                    if s == el {
                        return true;
                    }
                    if doc.is_element(s) && doc.name(s) == doc.name(el) {
                        break;
                    }
                }
                false
            }
            ("only-of-type", _) => ctx
                .siblings(el)
                .iter()
                .all(|&s| s == el || !doc.is_element(s) || doc.name(s) != doc.name(el)),
            (n, PseudoData::Str(f)) if n.starts_with("nth-") => {
                let Ok((a, b)) = nth_parse(f) else {
                    return false;
                };
                let sib = ctx.siblings(el);
                let of_type = n.ends_with("of-type");
                let last = n.starts_with("nth-last");
                let it: Box<dyn Iterator<Item = &NodeId>> = if last {
                    Box::new(sib.iter().rev())
                } else {
                    Box::new(sib.iter())
                };
                let mut pos = 0;
                for &s in it {
                    if s == el {
                        break;
                    }
                    if doc.is_element(s) && (!of_type || doc.name(s) == doc.name(el)) {
                        pos += 1;
                    }
                }
                nth_check(a, b, pos)
            }
            ("contains", PseudoData::Str(t)) => text_content(doc, el).contains(t.as_str()),
            ("icontains", PseudoData::Str(t)) => text_content(doc, el)
                .to_lowercase()
                .contains(&t.to_lowercase()),
            _ => false,
        },
        _ => false,
    }
}

fn text_content(doc: &Doc, el: NodeId) -> String {
    // adapter.getText: first child text/cdata only
    doc.children(el)
        .first()
        .and_then(|&c| doc.text_value(c))
        .unwrap_or("")
        .to_string()
}

fn has(ctx: &Ctx, el: NodeId, sel: &Selector) -> bool {
    // relative selectors: leading traversal relative to `el`
    for compound in sel {
        let found = match compound.first() {
            Some(Tok::Child) => ctx
                .doc
                .children(el)
                .iter()
                .any(|&c| ctx.doc.is_element(c) && match_compound(ctx, c, &compound[1..])),
            Some(Tok::Adjacent) | Some(Tok::Sibling) => {
                let sib = ctx.siblings(el);
                let pos = sib.iter().position(|&s| s == el).unwrap_or(sib.len());
                let next: Vec<NodeId> = sib[pos + 1..]
                    .iter()
                    .copied()
                    .filter(|&s| ctx.doc.is_element(s))
                    .collect();
                if compound[0] == Tok::Adjacent {
                    next.first()
                        .is_some_and(|&n| match_compound(ctx, n, &compound[1..]))
                } else {
                    next.iter().any(|&n| match_compound(ctx, n, &compound[1..]))
                }
            }
            _ => {
                let mut stack: Vec<NodeId> = ctx.doc.children(el).to_vec();
                let mut ok = false;
                while let Some(c) = stack.pop() {
                    if ctx.doc.is_element(c) {
                        if match_compound_within(ctx, c, compound, el) {
                            ok = true;
                            break;
                        }
                        stack.extend(ctx.doc.children(c).iter().rev());
                    }
                }
                ok
            }
        };
        if found {
            return true;
        }
    }
    false
}

fn match_compound_within(ctx: &Ctx, el: NodeId, compound: &[Tok], _scope: NodeId) -> bool {
    match_compound(ctx, el, compound)
}

pub fn matches_any(ctx: &Ctx, el: NodeId, sel: &Selector) -> bool {
    sel.iter().any(|c| {
        // css-select absolutizes relative selectors (`> g`) as `:scope > g`
        if c.first()
            .is_some_and(|t| t.is_traversal() && *t != Tok::Descendant)
        {
            let mut v = vec![Tok::Pseudo {
                name: "scope".into(),
                data: PseudoData::None,
            }];
            v.extend(c.iter().cloned());
            match_compound(ctx, el, &v)
        } else {
            match_compound(ctx, el, c)
        }
    })
}

/// Match a token list (left-to-right order) ending at `el`.
fn match_compound(ctx: &Ctx, el: NodeId, toks: &[Tok]) -> bool {
    let Some((last, rest)) = toks.split_last() else {
        return true;
    };
    match last {
        Tok::Descendant => {
            let mut cur = ctx.element_parent(el);
            while let Some(p) = cur {
                if match_compound(ctx, p, rest) {
                    return true;
                }
                cur = ctx.element_parent(p);
            }
            false
        }
        Tok::Child => ctx
            .element_parent(el)
            .is_some_and(|p| match_compound(ctx, p, rest)),
        Tok::Parent => ctx
            .doc
            .children(el)
            .iter()
            .any(|&c| ctx.doc.is_element(c) && match_compound(ctx, c, rest)),
        Tok::Sibling => {
            for &s in ctx.siblings(el) {
                if s == el {
                    break;
                }
                if ctx.doc.is_element(s) && match_compound(ctx, s, rest) {
                    return true;
                }
            }
            false
        }
        Tok::Adjacent => {
            let mut last_el = None;
            for &s in ctx.siblings(el) {
                if s == el {
                    break;
                }
                if ctx.doc.is_element(s) {
                    last_el = Some(s);
                }
            }
            last_el.is_some_and(|s| match_compound(ctx, s, rest))
        }
        t => simple_match(ctx, el, t) && match_compound(ctx, el, rest),
    }
}

/// css-select `is(elem, selector)`.
pub fn is(doc: &Doc, el: NodeId, sel: &Selector, parents: Option<&[Option<NodeId>]>) -> bool {
    let ctx = Ctx {
        doc,
        parents,
        scope: None,
    };
    matches_any(&ctx, el, sel)
}

/// css-select `selectAll(selector, root)` in document order.
pub fn select_all(doc: &Doc, root: NodeId, sel: &Selector) -> Vec<NodeId> {
    let ctx = Ctx {
        doc,
        parents: None,
        scope: Some(root),
    };
    let mut out = Vec::new();
    fn rec(ctx: &Ctx, id: NodeId, sel: &Selector, out: &mut Vec<NodeId>) {
        for &c in ctx.doc.children(id) {
            if ctx.doc.is_element(c) {
                if matches_any(ctx, c, sel) {
                    out.push(c);
                }
                rec(ctx, c, sel, out);
            }
        }
    }
    rec(&ctx, root, sel, &mut out);
    out
}

/// css-select `selectOne(selector, node)` restricted to descendants.
pub fn select_one(doc: &Doc, root: NodeId, sel: &Selector) -> Option<NodeId> {
    let ctx = Ctx {
        doc,
        parents: None,
        scope: Some(root),
    };
    fn rec(ctx: &Ctx, id: NodeId, sel: &Selector) -> Option<NodeId> {
        for &c in ctx.doc.children(id) {
            if ctx.doc.is_element(c) {
                if matches_any(ctx, c, sel) {
                    return Some(c);
                }
                if let Some(f) = rec(ctx, c, sel) {
                    return Some(f);
                }
            }
        }
        None
    }
    let _ = ROOT;
    rec(&ctx, root, sel)
}
