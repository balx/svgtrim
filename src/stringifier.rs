//! Port of svgo's lib/stringifier.js.

use crate::collections::TEXT_ELEMS;
use crate::xast::{Doc, Kind, NodeId, ROOT};

#[derive(Clone, Debug)]
pub struct Js2Svg {
    pub pretty: bool,
    pub indent: String,
    pub eol: &'static str,
    pub final_newline: bool,
    pub use_short_tags: bool,
}

impl Default for Js2Svg {
    fn default() -> Self {
        Js2Svg {
            pretty: false,
            indent: "    ".into(),
            eol: "\n",
            final_newline: false,
            use_short_tags: true,
        }
    }
}

struct St<'a> {
    o: &'a Js2Svg,
    out: String,
    text_context: Option<NodeId>,
    level: usize,
}

pub fn stringify(doc: &Doc, o: &Js2Svg) -> String {
    let mut st = St {
        o,
        out: String::new(),
        text_context: None,
        level: 0,
    };
    node(doc, ROOT, &mut st);
    let mut svg = st.out;
    if o.final_newline && !svg.is_empty() && !svg.ends_with('\n') {
        svg.push_str(o.eol);
    }
    svg
}

fn eol(st: &mut St) {
    if st.o.pretty {
        st.out.push_str(st.o.eol);
    }
}

fn indent(st: &mut St) {
    if st.o.pretty && st.text_context.is_none() {
        for _ in 0..st.level - 1 {
            st.out.push_str(&st.o.indent);
        }
    }
}

fn node(doc: &Doc, id: NodeId, st: &mut St) {
    st.level += 1;
    for &c in doc.children(id) {
        match doc.kind(c) {
            Kind::Element { .. } => element(doc, c, st),
            Kind::Text(v) => {
                indent(st);
                escape(&mut st.out, v, true);
                if st.text_context.is_none() {
                    eol(st);
                }
            }
            Kind::Doctype(d) => {
                st.out.push_str("<!DOCTYPE");
                st.out.push_str(d);
                st.out.push('>');
                eol(st);
            }
            Kind::Instruction { name, value } => {
                st.out.push_str("<?");
                st.out.push_str(name);
                st.out.push(' ');
                st.out.push_str(value);
                st.out.push_str("?>");
                eol(st);
            }
            Kind::Comment(v) => {
                st.out.push_str("<!--");
                st.out.push_str(v);
                st.out.push_str("-->");
                eol(st);
            }
            Kind::Cdata(v) => {
                indent(st);
                st.out.push_str("<![CDATA[");
                st.out.push_str(v);
                st.out.push_str("]]>");
                eol(st);
            }
            Kind::Root => {}
        }
    }
    st.level -= 1;
}

fn escape(out: &mut String, v: &str, text: bool) {
    let b = v.as_bytes();
    let mut last = 0;
    for (i, &c) in b.iter().enumerate() {
        let rep = match c {
            b'&' => "&amp;",
            b'\'' if text => "&apos;",
            b'"' => "&quot;",
            b'>' => "&gt;",
            b'<' => "&lt;",
            _ => continue,
        };
        out.push_str(&v[last..i]);
        out.push_str(rep);
        last = i + 1;
    }
    out.push_str(&v[last..]);
}

fn attributes(doc: &Doc, id: NodeId, st: &mut St) {
    for (n, v) in doc.attrs(id).iter() {
        st.out.push(' ');
        st.out.push_str(n);
        st.out.push_str("=\"");
        escape(&mut st.out, v, false);
        st.out.push('"');
    }
}

fn element(doc: &Doc, id: NodeId, st: &mut St) {
    let name = doc.name(id);
    if doc.child_count(id) == 0 {
        indent(st);
        st.out.push('<');
        st.out.push_str(name);
        attributes(doc, id, st);
        if st.o.use_short_tags {
            st.out.push_str("/>");
        } else {
            st.out.push('>');
            eol(st);
            st.out.push_str("</");
            st.out.push_str(name);
            st.out.push('>');
        }
        eol(st);
        return;
    }
    // defaults: open-end newline, close-start indent, close-end newline
    let mut open_eol = true;
    let mut close_indent = true;
    let mut close_eol = true;
    let mut open_indent = true;
    if st.text_context.is_some() {
        open_eol = false;
        close_eol = false;
        open_indent = false;
    } else if TEXT_ELEMS.contains(&name) {
        open_eol = false;
        close_indent = false;
        st.text_context = Some(id);
    }
    let open_ind = if open_indent {
        cur_indent(st, id)
    } else {
        String::new()
    };
    let close_ind = if close_indent {
        cur_indent(st, id)
    } else {
        String::new()
    };
    st.out.push_str(&open_ind);
    st.out.push('<');
    st.out.push_str(name);
    attributes(doc, id, st);
    st.out.push('>');
    if open_eol {
        eol(st);
    }
    node(doc, id, st);
    if st.text_context == Some(id) {
        st.text_context = None;
    }
    st.out.push_str(&close_ind);
    st.out.push_str("</");
    st.out.push_str(name);
    st.out.push('>');
    if close_eol {
        eol(st);
    }
}

/// createIndent as evaluated at element start (before textContext is set for this node).
fn cur_indent(st: &St, id: NodeId) -> String {
    // svgo evaluates createIndent before setting textContext = node
    let in_text = st.text_context.is_some_and(|t| t != id);
    if st.o.pretty && !in_text {
        st.o.indent.repeat(st.level - 1)
    } else {
        String::new()
    }
}
