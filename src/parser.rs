//! XML parser reproducing the behavior of sax 1.6.1 in strict + xmlns mode, as
//! configured by svgo's lib/parser.js. In strict mode every sax "strictFail"
//! is fatal for svgo (except "Unexpected end"), so those paths return errors.

use crate::collections::{SAX_ENTITIES, TEXT_ELEMS};
use crate::js;
use crate::xast::{Attrs, Doc, Kind, NodeId, ROOT};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ParseError {
    pub reason: String,
    pub line: usize,
    pub column: usize,
}

impl ParseError {
    /// svgo's `SvgoParserError.toString()`: message plus a code frame.
    pub fn render(&self, source: &str, file: Option<&str>) -> String {
        let lines: Vec<Vec<char>> = source
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).chars().collect())
            .collect();
        let (line, column) = (self.line, self.column);
        let start_line = line.saturating_sub(3);
        let end_line = (line + 2).min(lines.len());
        let width = end_line.to_string().len();
        let start_col = column.saturating_sub(54);
        let end_col = (column + 20).max(80);
        let mut code = Vec::new();
        for (index, l) in lines[start_line.min(end_line)..end_line].iter().enumerate() {
            let slice = |a: usize, b: usize| -> String {
                l.iter().skip(a).take(b.saturating_sub(a)).collect()
            };
            let line_slice = slice(start_col, end_col);
            let mut prefix = "";
            let mut suffix = "";
            if start_col != 0 {
                prefix = if start_col as isize > l.len() as isize - 1 {
                    " "
                } else {
                    "\u{2026}"
                };
            }
            if (end_col as isize) < l.len() as isize - 1 {
                suffix = "\u{2026}";
            }
            let number = start_line + 1 + index;
            let gutter = format!(" {:>width$} | ", number, width = width);
            if number == line {
                let gutter_spacing: String = gutter
                    .chars()
                    .map(|c| if c == '|' { '|' } else { ' ' })
                    .collect();
                let line_spacing: String =
                    format!("{}{}", prefix, slice(start_col, column.saturating_sub(1)))
                        .chars()
                        .map(|c| if c == '\t' { '\t' } else { ' ' })
                        .collect();
                code.push(format!(
                    ">{}{}{}{}\n {}{}^",
                    gutter, prefix, line_slice, suffix, gutter_spacing, line_spacing
                ));
            } else {
                code.push(format!(" {}{}{}{}", gutter, prefix, line_slice, suffix));
            }
        }
        format!(
            "SvgoParserError: {}:{}:{}: {}\n\n{}\n",
            file.unwrap_or("<input>"),
            line,
            column,
            self.reason,
            code.join("\n")
        )
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<input>:{}:{}: {}", self.line, self.column, self.reason)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum S {
    Begin,
    BeginWhitespace,
    Text,
    TextEntity,
    OpenWaka,
    SgmlDecl,
    SgmlDeclQuoted,
    Doctype,
    DoctypeQuoted,
    DoctypeDtd,
    DoctypeDtdQuoted,
    Comment,
    CommentEnding,
    CommentEnded,
    Cdata,
    CdataEnding,
    CdataEnding2,
    ProcInst,
    ProcInstBody,
    ProcInstEnding,
    OpenTag,
    OpenTagSlash,
    Attrib,
    AttribName,
    AttribNameSawWhite,
    AttribValue,
    AttribValueQuoted,
    AttribValueClosed,
    AttribValueEntityQ,
    CloseTag,
    CloseTagSawWhite,
}

struct OpenTag {
    name: String,
    /// namespace scope (prefix -> uri), inherited
    ns: Vec<(String, String)>,
}

struct Parser<'a> {
    state: S,
    text: String,
    tag_name: String,
    attrib_name: String,
    attrib_value: String,
    attrib_list: Vec<(String, String)>,
    pending_ns: Vec<(String, String)>,
    comment: String,
    sgml_decl: String,
    doctype: String,
    saw_doctype: bool,
    doctype_open: bool,
    cdata: String,
    proc_name: String,
    proc_body: String,
    entity: String,
    q: char,
    entity_return: S,
    entity_in_attr: bool,
    tags: Vec<OpenTag>,
    saw_root: bool,
    closed_root: bool,
    entities: HashMap<String, String>,
    entity_count: usize,
    entity_depth: usize,
    /// byte offset reached in the top-level input (for error positions)
    pos: usize,
    // tree building
    doc: Doc,
    stack: Vec<NodeId>,
    data: &'a str,
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '\t')
}

fn is_name_start(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}')
}

fn is_name_body(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}' | '.' | '0'..='9' | '-')
}

fn is_xml_char(n: u32) -> bool {
    n == 0x9
        || n == 0xa
        || n == 0xd
        || (0x20..=0xd7ff).contains(&n)
        || (0xe000..=0xfffd).contains(&n)
        || (0x10000..=0x10ffff).contains(&n)
}

/// Properties reachable through `Object.prototype`, which sax's namespace
/// lookup (`tag.ns[prefix]`) treats as bound.
const OBJECT_PROTO: &[&str] = &[
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

type R = Result<(), ParseError>;

impl<'a> Parser<'a> {
    fn fail(&self, msg: &str) -> ParseError {
        // position of the top-level cursor (entity expansions are not counted)
        let consumed = &self.data[..self.pos.min(self.data.len())];
        let line = consumed.matches('\n').count();
        let column = consumed
            .rsplit('\n')
            .next()
            .map_or(0, |l| l.encode_utf16().count());
        ParseError {
            reason: msg.to_string(),
            line: line + 1,
            column,
        }
    }

    fn ns_lookup(&self, prefix: &str) -> Option<String> {
        for (p, u) in self.pending_ns.iter().rev() {
            if p == prefix {
                return Some(u.clone());
            }
        }
        for t in self.tags.iter().rev() {
            for (p, u) in t.ns.iter().rev() {
                if p == prefix {
                    return Some(u.clone());
                }
            }
        }
        match prefix {
            "xml" => Some("http://www.w3.org/XML/1998/namespace".into()),
            "xmlns" => Some("http://www.w3.org/2000/xmlns/".into()),
            p if OBJECT_PROTO.contains(&p) => Some("[native]".into()),
            _ => None,
        }
    }

    fn close_text(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let current = *self.stack.last().unwrap();
        if current != ROOT {
            let name = self.doc.name(current);
            if TEXT_ELEMS.contains(&name) {
                let id = self.doc.alloc(Kind::Text(text));
                self.doc.push_child(current, id);
            } else {
                let v = js::trim(&text);
                if !v.is_empty() {
                    let id = self.doc.alloc(Kind::Text(v.to_string()));
                    self.doc.push_child(current, id);
                }
            }
        }
    }

    fn push_node(&mut self, kind: Kind) {
        self.close_text();
        let id = self.doc.alloc(kind);
        let current = *self.stack.last().unwrap();
        self.doc.push_child(current, id);
    }

    fn on_doctype(&mut self) {
        let doctype = std::mem::take(&mut self.doctype);
        self.push_node(Kind::Doctype(doctype.clone()));
        // svgo: entityDeclaration.lastIndex = doctype.indexOf('['), applied to the whole input
        if let Some(pos16) = doctype.encode_utf16().position(|u| u == b'[' as u16) {
            let start = utf16_to_byte(self.data, pos16);
            for (name, value) in scan_entities(&self.data[start..]) {
                self.entities.insert(name, value);
            }
        }
    }

    fn attrib(&mut self) -> R {
        let name = std::mem::take(&mut self.attrib_name);
        let value = std::mem::take(&mut self.attrib_value);
        let (prefix, local) = qname(&name, true);
        if prefix == "xmlns" {
            if local == "xml" && value != "http://www.w3.org/XML/1998/namespace" {
                return Err(
                    self.fail("xml: prefix must be bound to http://www.w3.org/XML/1998/namespace")
                );
            } else if local == "xmlns" && value != "http://www.w3.org/2000/xmlns/" {
                return Err(
                    self.fail("xmlns: prefix must be bound to http://www.w3.org/2000/xmlns/")
                );
            }
            self.pending_ns.push((local.to_string(), value.clone()));
        }
        self.attrib_list.push((name, value));
        Ok(())
    }

    fn open_tag(&mut self, self_closing: bool) -> R {
        let (prefix, _) = qname(&self.tag_name, false);
        if !prefix.is_empty() && self.ns_lookup(prefix).is_none_or(|u| u.is_empty()) {
            return Err(self.fail(&format!("Unbound namespace prefix: {:?}", self.tag_name)));
        }
        for (name, _) in &self.attrib_list {
            let (prefix, _) = qname(name, true);
            if !prefix.is_empty()
                && prefix != "xmlns"
                && self.ns_lookup(prefix).is_none_or(|u| u.is_empty())
            {
                return Err(self.fail(&format!("Unbound namespace prefix: {:?}", prefix)));
            }
        }
        self.saw_root = true;
        // sax's duplicate check never matches in xmlns mode: the first
        // occurrence keeps its position, the last value wins.
        let mut attrs = Attrs::default();
        for (n, v) in std::mem::take(&mut self.attrib_list) {
            attrs.set(&n, v);
        }
        let ns = std::mem::take(&mut self.pending_ns);
        self.tags.push(OpenTag {
            name: self.tag_name.clone(),
            ns,
        });
        // builder: onopentag
        self.close_text();
        let id = self.doc.alloc(Kind::Element {
            name: self.tag_name.clone(),
            attrs,
        });
        let current = *self.stack.last().unwrap();
        self.doc.push_child(current, id);
        self.stack.push(id);
        if !self_closing {
            self.state = S::Text;
            self.tag_name.clear();
        }
        Ok(())
    }

    fn close_tag(&mut self) -> R {
        if self.tag_name.is_empty() {
            return Err(self.fail("Weird empty close tag."));
        }
        match self.tags.last() {
            Some(t) if t.name == self.tag_name => {}
            Some(_) => return Err(self.fail("Unexpected close tag")),
            None => return Err(self.fail(&format!("Unmatched closing tag: {}", self.tag_name))),
        }
        self.tags.pop();
        self.close_text();
        self.stack.pop();
        if self.tags.is_empty() {
            self.closed_root = true;
        }
        self.tag_name.clear();
        self.state = S::Text;
        Ok(())
    }

    fn parse_entity(&self) -> Result<String, ParseError> {
        let entity = &self.entity;
        if let Some(v) = self
            .entities
            .get(entity.as_str())
            .cloned()
            .or_else(|| builtin_entity(entity))
        {
            return Ok(v.clone());
        }
        let lc = entity.to_lowercase();
        if let Some(v) = self
            .entities
            .get(lc.as_str())
            .cloned()
            .or_else(|| builtin_entity(&lc))
        {
            return Ok(v.clone());
        }
        let invalid = || self.fail("Invalid character entity");
        let (digits, radix) = if let Some(h) = lc.strip_prefix("#x") {
            (h, 16)
        } else if let Some(d) = lc.strip_prefix('#') {
            (d, 10)
        } else {
            return Err(invalid());
        };
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() || digits.len() > 8 || !digits.chars().all(|c| c.is_digit(radix)) {
            return Err(invalid());
        }
        let num = u32::from_str_radix(digits, radix).map_err(|_| invalid())?;
        if num > 0x10ffff || !is_xml_char(num) {
            return Err(invalid());
        }
        Ok(char::from_u32(num).ok_or_else(invalid)?.to_string())
    }

    fn write(&mut self, chunk: &str) -> R {
        let top = self.entity_depth == 0;
        let b = chunk.as_bytes();
        let mut i = 0;
        while i < b.len() {
            // bulk paths for the two hottest states (same result as per-char steps)
            let bulk_end = match self.state {
                S::Text if self.saw_root && !self.closed_root => {
                    b[i..].iter().position(|&c| c == b'<' || c == b'&')
                }
                S::AttribValueQuoted => {
                    let q = self.q as u8;
                    b[i..].iter().position(|&c| c == q || c == b'&')
                }
                _ => Some(0),
            };
            let n = bulk_end.unwrap_or(b.len() - i);
            if n > 0 {
                let s = &chunk[i..i + n];
                if self.state == S::Text {
                    self.text.push_str(s);
                } else {
                    self.attrib_value.push_str(s);
                }
                i += n;
                if top {
                    self.pos = i;
                }
                continue;
            }
            let c = chunk[i..].chars().next().unwrap();
            i += c.len_utf8();
            if top {
                self.pos = i;
            }
            self.step(c)?;
        }
        Ok(())
    }

    fn step(&mut self, c: char) -> R {
        match self.state {
            S::Begin => {
                self.state = S::BeginWhitespace;
                if c == '\u{feff}' {
                    return Ok(());
                }
                self.begin_whitespace(c)?;
            }
            S::BeginWhitespace => self.begin_whitespace(c)?,
            S::Text => {
                if c == '<' {
                    self.state = S::OpenWaka;
                } else {
                    if !is_ws(c) && (!self.saw_root || self.closed_root) {
                        return Err(self.fail("Text data outside of root node."));
                    }
                    if c == '&' {
                        self.state = S::TextEntity;
                        self.entity_return = S::Text;
                        self.entity_in_attr = false;
                    } else {
                        self.text.push(c);
                    }
                }
            }
            S::OpenWaka => {
                if c == '!' {
                    self.state = S::SgmlDecl;
                    self.sgml_decl.clear();
                } else if is_ws(c) {
                } else if is_name_start(c) {
                    self.state = S::OpenTag;
                    self.tag_name.clear();
                    self.tag_name.push(c);
                } else if c == '/' {
                    self.state = S::CloseTag;
                    self.tag_name.clear();
                } else if c == '?' {
                    self.state = S::ProcInst;
                    self.proc_name.clear();
                    self.proc_body.clear();
                } else {
                    return Err(self.fail("Unencoded <"));
                }
            }
            S::SgmlDecl => {
                if self.sgml_decl.is_empty() && c == '-' {
                    // may become "--"
                    self.sgml_decl.push(c);
                    return Ok(());
                }
                if self.sgml_decl == "-" && c == '-' {
                    self.state = S::Comment;
                    self.comment.clear();
                    self.sgml_decl.clear();
                    return Ok(());
                }
                let candidate = format!("{}{}", self.sgml_decl, c);
                if self.doctype_open && !self.sgml_decl.is_empty() {
                    self.state = S::DoctypeDtd;
                    self.doctype.push_str("<!");
                    self.doctype.push_str(&candidate);
                    self.sgml_decl.clear();
                } else if candidate.eq_ignore_ascii_case("[CDATA[") {
                    self.state = S::Cdata;
                    self.sgml_decl.clear();
                    self.cdata.clear();
                } else if candidate.eq_ignore_ascii_case("DOCTYPE") {
                    self.state = S::Doctype;
                    if self.saw_doctype || self.saw_root {
                        return Err(self.fail("Inappropriately located doctype declaration"));
                    }
                    self.doctype.clear();
                    self.doctype_open = true;
                    self.sgml_decl.clear();
                } else if c == '>' {
                    self.close_text();
                    self.sgml_decl.clear();
                    self.state = S::Text;
                } else if c == '"' || c == '\'' {
                    // sax doesn't record the quote here, so the quoted state
                    // only ends on a stale `parser.q` (usually '' = never)
                    self.state = S::SgmlDeclQuoted;
                    self.sgml_decl.push(c);
                } else {
                    self.sgml_decl.push(c);
                }
            }
            S::SgmlDeclQuoted => {
                if c == self.q {
                    self.state = S::SgmlDecl;
                    self.q = '\0';
                }
                self.sgml_decl.push(c);
            }
            S::Doctype => {
                if c == '>' {
                    self.state = S::Text;
                    self.on_doctype();
                    self.saw_doctype = true;
                    self.doctype_open = false;
                } else {
                    self.doctype.push(c);
                    if c == '[' {
                        self.state = S::DoctypeDtd;
                    } else if c == '"' || c == '\'' {
                        self.state = S::DoctypeQuoted;
                        self.q = c;
                    }
                }
            }
            S::DoctypeQuoted => {
                self.doctype.push(c);
                if c == self.q {
                    self.q = '\0';
                    self.state = S::Doctype;
                }
            }
            S::DoctypeDtd => {
                if c == ']' {
                    self.doctype.push(c);
                    self.state = S::Doctype;
                } else if c == '<' {
                    self.state = S::OpenWaka;
                } else if c == '"' || c == '\'' {
                    self.doctype.push(c);
                    self.state = S::DoctypeDtdQuoted;
                    self.q = c;
                } else {
                    self.doctype.push(c);
                }
            }
            S::DoctypeDtdQuoted => {
                self.doctype.push(c);
                if c == self.q {
                    self.state = S::DoctypeDtd;
                    self.q = '\0';
                }
            }
            S::Comment => {
                if c == '-' {
                    self.state = S::CommentEnding;
                } else {
                    self.comment.push(c);
                }
            }
            S::CommentEnding => {
                if c == '-' {
                    self.state = S::CommentEnded;
                    let comment = std::mem::take(&mut self.comment);
                    if !comment.is_empty() {
                        self.push_node(Kind::Comment(js::trim(&comment).to_string()));
                    }
                } else {
                    self.comment.push('-');
                    self.comment.push(c);
                    self.state = S::Comment;
                }
            }
            S::CommentEnded => {
                if c != '>' {
                    return Err(self.fail("Malformed comment"));
                } else if self.doctype_open {
                    self.state = S::DoctypeDtd;
                } else {
                    self.state = S::Text;
                }
            }
            S::Cdata => {
                if c == ']' {
                    self.state = S::CdataEnding;
                } else {
                    self.cdata.push(c);
                }
            }
            S::CdataEnding => {
                if c == ']' {
                    self.state = S::CdataEnding2;
                } else {
                    self.cdata.push(']');
                    self.cdata.push(c);
                    self.state = S::Cdata;
                }
            }
            S::CdataEnding2 => {
                if c == '>' {
                    let cdata = std::mem::take(&mut self.cdata);
                    if !cdata.is_empty() {
                        self.push_node(Kind::Cdata(cdata));
                    } else {
                        self.close_text();
                    }
                    self.state = S::Text;
                } else if c == ']' {
                    self.cdata.push(']');
                } else {
                    self.cdata.push_str("]]");
                    self.cdata.push(c);
                    self.state = S::Cdata;
                }
            }
            S::ProcInst => {
                if c == '?' {
                    self.state = S::ProcInstEnding;
                } else if is_ws(c) {
                    self.state = S::ProcInstBody;
                } else {
                    self.proc_name.push(c);
                }
            }
            S::ProcInstBody => {
                if self.proc_body.is_empty() && is_ws(c) {
                } else if c == '?' {
                    self.state = S::ProcInstEnding;
                } else {
                    self.proc_body.push(c);
                }
            }
            S::ProcInstEnding => {
                if c == '>' {
                    let name = std::mem::take(&mut self.proc_name);
                    let value = std::mem::take(&mut self.proc_body);
                    self.push_node(Kind::Instruction { name, value });
                    self.state = S::Text;
                } else {
                    self.proc_body.push('?');
                    self.proc_body.push(c);
                    self.state = S::ProcInstBody;
                }
            }
            S::OpenTag => {
                if is_name_body(c) {
                    self.tag_name.push(c);
                } else {
                    // newTag
                    self.close_text();
                    self.attrib_list.clear();
                    self.pending_ns.clear();
                    if c == '>' {
                        self.open_tag(false)?;
                    } else if c == '/' {
                        self.state = S::OpenTagSlash;
                    } else {
                        if !is_ws(c) {
                            return Err(self.fail("Invalid character in tag name"));
                        }
                        self.state = S::Attrib;
                    }
                }
            }
            S::OpenTagSlash => {
                if c == '>' {
                    self.open_tag(true)?;
                    self.close_tag()?;
                } else {
                    return Err(self.fail("Forward-slash in opening tag not followed by >"));
                }
            }
            S::Attrib => {
                if is_ws(c) {
                } else if c == '>' {
                    self.open_tag(false)?;
                } else if c == '/' {
                    self.state = S::OpenTagSlash;
                } else if is_name_start(c) {
                    self.attrib_name.clear();
                    self.attrib_name.push(c);
                    self.attrib_value.clear();
                    self.state = S::AttribName;
                } else {
                    return Err(self.fail("Invalid attribute name"));
                }
            }
            S::AttribName => {
                if c == '=' {
                    self.state = S::AttribValue;
                } else if c == '>' {
                    return Err(self.fail("Attribute without value"));
                } else if is_ws(c) {
                    self.state = S::AttribNameSawWhite;
                } else if is_name_body(c) {
                    self.attrib_name.push(c);
                } else {
                    return Err(self.fail("Invalid attribute name"));
                }
            }
            S::AttribNameSawWhite => {
                if c == '=' {
                    self.state = S::AttribValue;
                } else if is_ws(c) {
                } else {
                    return Err(self.fail("Attribute without value"));
                }
            }
            S::AttribValue => {
                if is_ws(c) {
                } else if c == '"' || c == '\'' {
                    self.q = c;
                    self.state = S::AttribValueQuoted;
                } else {
                    return Err(self.fail("Unquoted attribute value"));
                }
            }
            S::AttribValueQuoted => {
                if c != self.q {
                    if c == '&' {
                        self.state = S::AttribValueEntityQ;
                        self.entity_return = S::AttribValueQuoted;
                        self.entity_in_attr = true;
                    } else {
                        self.attrib_value.push(c);
                    }
                    return Ok(());
                }
                self.attrib()?;
                self.q = '\0';
                self.state = S::AttribValueClosed;
            }
            S::AttribValueClosed => {
                if is_ws(c) {
                    self.state = S::Attrib;
                } else if c == '>' {
                    self.open_tag(false)?;
                } else if c == '/' {
                    self.state = S::OpenTagSlash;
                } else if is_name_start(c) {
                    return Err(self.fail("No whitespace between attributes"));
                } else {
                    return Err(self.fail("Invalid attribute name"));
                }
            }
            S::CloseTag => {
                if self.tag_name.is_empty() {
                    if is_ws(c) {
                    } else if !is_name_start(c) {
                        return Err(self.fail("Invalid tagname in closing tag."));
                    } else {
                        self.tag_name.push(c);
                    }
                } else if c == '>' {
                    self.close_tag()?;
                } else if is_name_body(c) {
                    self.tag_name.push(c);
                } else {
                    if !is_ws(c) {
                        return Err(self.fail("Invalid tagname in closing tag"));
                    }
                    self.state = S::CloseTagSawWhite;
                }
            }
            S::CloseTagSawWhite => {
                if is_ws(c) {
                } else if c == '>' {
                    self.close_tag()?;
                } else {
                    return Err(self.fail("Invalid characters in closing tag"));
                }
            }
            S::TextEntity | S::AttribValueEntityQ => {
                let return_state = self.entity_return;
                let in_attr = self.entity_in_attr;
                if c == ';' {
                    let parsed = self.parse_entity()?;
                    self.entity.clear();
                    self.state = return_state;
                    if !matches!(parsed.as_str(), "&" | ">" | "<" | "\"" | "'") {
                        self.entity_count += 1;
                        if self.entity_count > 512 {
                            return Err(self.fail("Parsed entity count exceeds max entity count"));
                        }
                        self.entity_depth += 1;
                        if self.entity_depth > 4 {
                            return Err(self.fail("Parsed entity depth exceeds max entity depth"));
                        }
                        self.write(&parsed)?;
                        self.entity_depth -= 1;
                    } else if in_attr {
                        self.attrib_value.push_str(&parsed);
                    } else {
                        self.text.push_str(&parsed);
                    }
                } else if c == '#'
                    || if self.entity.is_empty() {
                        is_name_start(c)
                    } else {
                        is_name_body(c)
                    }
                {
                    self.entity.push(c);
                } else {
                    return Err(self.fail("Invalid character in entity name"));
                }
            }
        }
        Ok(())
    }

    fn begin_whitespace(&mut self, c: char) -> R {
        if c == '<' {
            self.state = S::OpenWaka;
        } else if !is_ws(c) {
            return Err(self.fail("Non-whitespace before first tag."));
        }
        Ok(())
    }
}

fn qname(name: &str, attribute: bool) -> (&str, &str) {
    if attribute && name == "xmlns" {
        return ("xmlns", "");
    }
    match name.find(':') {
        None => ("", name),
        Some(i) => {
            let rest = &name[i + 1..];
            (&name[..i], rest.split(':').next().unwrap_or(""))
        }
    }
}

fn utf16_to_byte(s: &str, pos16: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= pos16 {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

/// `/<!ENTITY\s+(\S+)\s+(?:'([^']+)'|"([^"]+)")\s*>/g`
/// sax's (non-strict) entity table.
fn builtin_entity(name: &str) -> Option<String> {
    static M: std::sync::OnceLock<HashMap<&'static str, &'static str>> = std::sync::OnceLock::new();
    M.get_or_init(|| SAX_ENTITIES.iter().copied().collect())
        .get(name)
        .map(|v| v.to_string())
}

fn scan_entities(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(off) = s[from..].find("<!ENTITY") {
        let start = from + off;
        from = start + 1;
        let rest = &s[start + 8..];
        let after_ws = js::trim_start(rest);
        if after_ws.len() == rest.len() {
            continue;
        }
        let name_len = after_ws.find(js::is_space).unwrap_or(after_ws.len());
        if name_len == 0 {
            continue;
        }
        let name = &after_ws[..name_len];
        let rest2 = &after_ws[name_len..];
        let after_ws2 = js::trim_start(rest2);
        if after_ws2.len() == rest2.len() {
            continue;
        }
        let Some(q) = after_ws2.chars().next().filter(|c| *c == '\'' || *c == '"') else {
            continue;
        };
        let body = &after_ws2[1..];
        let Some(end) = body.find(q) else { continue };
        if end == 0 {
            continue;
        }
        let value = &body[..end];
        if !js::trim_start(&body[end + 1..]).starts_with('>') {
            continue;
        }
        out.push((name.to_string(), value.to_string()));
        from = s.len() - js::trim_start(&body[end + 1..]).len() + 1;
    }
    out
}

pub fn parse_svg(data: &str) -> Result<Doc, ParseError> {
    let mut p = Parser {
        state: S::Begin,
        text: String::new(),
        tag_name: String::new(),
        attrib_name: String::new(),
        attrib_value: String::new(),
        attrib_list: Vec::new(),
        pending_ns: Vec::new(),
        comment: String::new(),
        sgml_decl: String::new(),
        doctype: String::new(),
        saw_doctype: false,
        doctype_open: false,
        cdata: String::new(),
        proc_name: String::new(),
        proc_body: String::new(),
        entity: String::new(),
        q: '\0',
        entity_return: S::Text,
        entity_in_attr: false,
        tags: Vec::new(),
        saw_root: false,
        closed_root: false,
        entities: HashMap::new(),
        entity_count: 0,
        entity_depth: 0,
        pos: 0,
        doc: Doc::new(),
        stack: vec![ROOT],
        data,
    };
    p.write(data)?;
    // end()
    if p.saw_root && !p.closed_root {
        return Err(p.fail("Unclosed root tag"));
    }
    // "Unexpected end" errors are ignored by svgo
    p.close_text();
    Ok(p.doc)
}
