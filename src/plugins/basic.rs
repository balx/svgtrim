//! Small preset-default plugins.

use super::Params;
use crate::collections::{
    ATTRS_GROUPS_DEPRECATED, EDITOR_NAMESPACES, INHERITABLE_ATTRS,
    PRESENTATION_NON_INHERITABLE_GROUP_ATTRS,
};
use crate::js;
use crate::json::Json;
use crate::style::{self, collect_stylesheet, compute_style};
use crate::tools::{attrs_group, find_references};
use crate::xast::{Doc, Kind, NodeId, Visitor, visit};

/// Helper: a visitor from an element-enter closure.
struct Enter<F: FnMut(&mut Doc, NodeId, NodeId) -> bool>(F);
impl<F: FnMut(&mut Doc, NodeId, NodeId) -> bool> Visitor for Enter<F> {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        (self.0)(doc, node, parent)
    }
}

pub fn visit_enter(doc: &mut Doc, f: impl FnMut(&mut Doc, NodeId, NodeId) -> bool) {
    visit(doc, &mut Enter(f));
}

/// Visit elements only (enter).
pub fn visit_elements(doc: &mut Doc, mut f: impl FnMut(&mut Doc, NodeId, NodeId) -> bool) {
    visit_enter(doc, |doc, n, p| {
        if doc.is_element(n) {
            f(doc, n, p)
        } else {
            false
        }
    });
}

pub fn remove_doctype(doc: &mut Doc, _: &Params) {
    visit_enter(doc, |doc, n, p| {
        if matches!(doc.kind(n), Kind::Doctype(_)) {
            doc.detach(n, p);
        }
        false
    });
}

pub fn remove_xml_proc_inst(doc: &mut Doc, _: &Params) {
    visit_enter(doc, |doc, n, p| {
        if matches!(doc.kind(n), Kind::Instruction { name, .. } if name == "xml") {
            doc.detach(n, p);
        }
        false
    });
}

pub fn remove_comments(doc: &mut Doc, params: &Params) {
    // ponytail: patterns are matched as literal prefixes ("^...") or substrings,
    // not full JS regexes; the default /^!/ is exact.
    let patterns: Option<Vec<String>> = match params.get("preservePatterns") {
        None => Some(vec!["^!".into()]),
        Some(Json::Bool(false)) => None,
        Some(Json::Arr(a)) => Some(
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
        ),
        Some(_) => Some(vec!["^!".into()]),
    };
    visit_enter(doc, |doc, n, p| {
        if let Kind::Comment(v) = doc.kind(n) {
            if let Some(pats) = &patterns {
                let matched = pats.iter().any(|pat| match pat.strip_prefix('^') {
                    Some(prefix) => v.starts_with(prefix),
                    None => v.contains(pat.as_str()),
                });
                if matched {
                    return false;
                }
            }
            doc.detach(n, p);
        }
        false
    });
}

pub fn remove_deprecated_attrs(doc: &mut Doc, params: &Params) {
    let stylesheet = collect_stylesheet(doc);
    let mut in_stylesheet: Vec<String> = Vec::new();
    for rule in &stylesheet.rules {
        // css-what throws on selectors it can't parse, which aborts svgo
        if let Err(e) = crate::css::select::parse(&rule.selector) {
            doc.error = Some(e);
            return;
        }
        for name in style::selector_attribute_names(&rule.selector) {
            if !in_stylesheet.contains(&name) {
                in_stylesheet.push(name);
            }
        }
    }
    let remove_unsafe = params.bool("removeUnsafe", false);
    let has = |n: &str| in_stylesheet.iter().any(|a| a == n);
    visit_elements(doc, |doc, node, _| {
        let Some(cfg) = crate::style::elem_config(doc.name(node)) else {
            return false;
        };
        if cfg.attrs_groups.contains(&"core")
            && doc.attr(node, "xml:lang").is_some_and(|v| !v.is_empty())
            && !has("xml:lang")
            && doc.attr(node, "lang").is_some_and(|v| !v.is_empty())
        {
            doc.remove_attr(node, "xml:lang");
        }
        let mut process = |safe: &[&str], unsafe_: &[&str]| {
            for name in safe {
                if !has(name) {
                    doc.remove_attr(node, name);
                }
            }
            if remove_unsafe {
                for name in unsafe_ {
                    if !has(name) {
                        doc.remove_attr(node, name);
                    }
                }
            }
        };
        for group in cfg.attrs_groups {
            if let Some((_, safe, unsafe_)) =
                ATTRS_GROUPS_DEPRECATED.iter().find(|(n, _, _)| n == group)
            {
                process(safe, unsafe_);
            }
        }
        process(cfg.deprecated_safe, cfg.deprecated_unsafe);
        false
    });
}

pub fn remove_metadata(doc: &mut Doc, _: &Params) {
    visit_elements(doc, |doc, n, p| {
        if doc.is(n, "metadata") {
            doc.detach(n, p);
        }
        false
    });
}

pub fn remove_editors_ns_data(doc: &mut Doc, params: &Params) {
    let mut namespaces: Vec<String> = EDITOR_NAMESPACES.iter().map(|s| s.to_string()).collect();
    if let Some(Json::Arr(a)) = params.get("additionalNamespaces") {
        namespaces.extend(a.iter().filter_map(|v| v.as_str().map(String::from)));
    }
    let mut prefixes: Vec<String> = Vec::new();
    visit_elements(doc, |doc, node, parent| {
        if doc.is(node, "svg") {
            for (name, value) in doc.attrs(node).0.clone() {
                if let Some(p) = name.strip_prefix("xmlns:")
                    && namespaces.contains(&value)
                {
                    prefixes.push(p.to_string());
                    doc.remove_attr(node, &name);
                }
            }
        }
        for name in doc.attrs(node).names() {
            if let Some((prefix, _)) = name.split_once(':')
                && prefixes.iter().any(|p| p == prefix)
            {
                doc.remove_attr(node, &name);
            }
        }
        if let Some((prefix, _)) = doc.name(node).split_once(':')
            && prefixes.iter().any(|p| p == prefix)
        {
            doc.detach(node, parent);
        }
        false
    });
}

pub fn cleanup_attrs(doc: &mut Doc, params: &Params) {
    let newlines = params.bool("newlines", true);
    let trim = params.bool("trim", true);
    let spaces = params.bool("spaces", true);
    visit_elements(doc, |doc, node, _| {
        for (_, value) in doc.attrs_mut(node).0.iter_mut() {
            if newlines && value.contains('\n') {
                *value = replace_newlines(value);
            }
            if trim && js::trim(value).len() != value.len() {
                *value = js::trim(value).to_string();
            }
            if spaces && let Some(v) = collapse_spaces(value) {
                *value = v;
            }
        }
        false
    });
}

/// `/(\S)\r?\n(\S)/g -> "$1 $2"` then `/\r?\n/g -> ""`.
fn replace_newlines(s: &str) -> String {
    if !s.contains('\n') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // match (\S)\r?\n(\S) starting at i
        if !js::is_space(c) {
            let mut j = i + 1;
            if j < chars.len() && chars[j] == '\r' {
                j += 1;
            }
            if j < chars.len()
                && chars[j] == '\n'
                && j + 1 < chars.len()
                && !js::is_space(chars[j + 1])
            {
                out.push(c);
                out.push(' ');
                out.push(chars[j + 1]);
                i = j + 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out.replace("\r\n", "").replace('\n', "")
}

/// `/\s{2,}/g -> " "`.
fn collapse_spaces(s: &str) -> Option<String> {
    // fast path: no two consecutive whitespace chars
    let mut prev_ws = false;
    let mut found = false;
    for c in s.chars() {
        let ws = js::is_space(c);
        if ws && prev_ws {
            found = true;
            break;
        }
        prev_ws = ws;
    }
    if !found {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut run: Vec<char> = Vec::new();
    for c in s.chars() {
        if js::is_space(c) {
            run.push(c);
        } else {
            flush_run(&mut out, &mut run);
            out.push(c);
        }
    }
    flush_run(&mut out, &mut run);
    Some(out)
}

fn flush_run(out: &mut String, run: &mut Vec<char>) {
    if run.len() >= 2 {
        out.push(' ');
    } else {
        out.extend(run.iter());
    }
    run.clear();
}

pub fn merge_styles(doc: &mut Doc, _: &Params) {
    let mut first: Option<NodeId> = None;
    let mut collected = String::new();
    let mut cdata = false;
    visit_elements(doc, |doc, node, parent| {
        if doc.is(node, "foreignObject") {
            return true;
        }
        if !doc.is(node, "style") {
            return false;
        }
        if doc
            .attr(node, "type")
            .is_some_and(|t| !t.is_empty() && t != "text/css")
        {
            return false;
        }
        let mut css = String::new();
        for &c in doc.children(node) {
            match doc.kind(c) {
                Kind::Text(v) => css.push_str(v),
                Kind::Cdata(v) => {
                    cdata = true;
                    css.push_str(v);
                }
                _ => {}
            }
        }
        if js::trim(&css).is_empty() {
            doc.detach(node, parent);
            return false;
        }
        match doc.attr(node, "media") {
            None => collected.push_str(&css),
            Some(m) => {
                collected.push_str(&format!("@media {}{{{}}}", m, css));
                doc.remove_attr(node, "media");
            }
        }
        match first {
            None => first = Some(node),
            Some(f) => {
                doc.detach(node, parent);
                let kind = if cdata {
                    Kind::Cdata(collected.clone())
                } else {
                    Kind::Text(collected.clone())
                };
                let child = doc.alloc(kind);
                doc.replace_children(f, vec![child]);
            }
        }
        false
    });
}

pub fn remove_useless_defs(doc: &mut Doc, _: &Params) {
    visit_elements(doc, |doc, node, parent| {
        let name = doc.name(node);
        if name == "defs"
            || (style::elems_group("nonRendering").contains(&name) && !doc.has_attr(node, "id"))
        {
            let mut useful = Vec::new();
            collect_useful(doc, node, &mut useful);
            if useful.is_empty() {
                doc.detach(node, parent);
            }
            doc.replace_children(node, useful);
        }
        false
    });
}

fn collect_useful(doc: &Doc, node: NodeId, out: &mut Vec<NodeId>) {
    for &c in doc.children(node) {
        if doc.is_element(c) {
            if doc.has_attr(c, "id") || doc.is(c, "style") {
                out.push(c);
            } else {
                collect_useful(doc, c, out);
            }
        }
    }
}

pub fn remove_non_inheritable_group_attrs(doc: &mut Doc, _: &Params) {
    let presentation = attrs_group("presentation");
    visit_elements(doc, |doc, node, _| {
        if doc.is(node, "g") {
            for name in doc.attrs(node).names() {
                let n = name.as_str();
                if presentation.contains(&n)
                    && !INHERITABLE_ATTRS.contains(&n)
                    && !PRESENTATION_NON_INHERITABLE_GROUP_ATTRS.contains(&n)
                {
                    doc.remove_attr(node, n);
                }
            }
        }
        false
    });
}

pub fn remove_empty_text(doc: &mut Doc, params: &Params) {
    let text = params.bool("text", true);
    let tspan = params.bool("tspan", true);
    let tref = params.bool("tref", true);
    visit_elements(doc, |doc, node, parent| {
        if text && doc.is(node, "text") && doc.child_count(node) == 0 {
            doc.detach(node, parent);
        }
        if tspan && doc.is(node, "tspan") && doc.child_count(node) == 0 {
            doc.detach(node, parent);
        }
        if tref && doc.is(node, "tref") && !doc.has_attr(node, "xlink:href") {
            doc.detach(node, parent);
        }
        false
    });
}

pub fn convert_ellipse_to_circle(doc: &mut Doc, _: &Params) {
    visit_elements(doc, |doc, node, _| {
        if doc.is(node, "ellipse") {
            let rx = doc
                .attr(node, "rx")
                .filter(|v| !v.is_empty())
                .unwrap_or("0")
                .to_string();
            let ry = doc
                .attr(node, "ry")
                .filter(|v| !v.is_empty())
                .unwrap_or("0")
                .to_string();
            if rx == ry || rx == "auto" || ry == "auto" {
                doc.set_name(node, "circle");
                let radius = if rx == "auto" { ry } else { rx };
                doc.remove_attr(node, "rx");
                doc.remove_attr(node, "ry");
                doc.set_attr(node, "r", radius);
            }
        }
        false
    });
}

pub fn remove_empty_attrs(doc: &mut Doc, _: &Params) {
    let cond = attrs_group("conditionalProcessing");
    visit_elements(doc, |doc, node, _| {
        doc.attrs_mut(node)
            .0
            .retain(|(n, v)| !(v.is_empty() && !cond.contains(&n.as_str())));
        false
    });
}

pub fn remove_empty_containers(doc: &mut Doc, _: &Params) {
    let stylesheet = collect_stylesheet(doc);
    struct V {
        ss: style::Stylesheet,
        removed: Vec<String>,
        uses: Vec<(String, NodeId, NodeId)>,
    }
    impl Visitor for V {
        fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
            if doc.is(node, "use") {
                let found: Result<Vec<Vec<String>>, String> = doc
                    .attrs(node)
                    .iter()
                    .map(|(n, v)| find_references(n, v))
                    .collect();
                let ids = match found {
                    Ok(v) => v.concat(),
                    Err(e) => {
                        doc.error = Some(e);
                        return true;
                    }
                };
                for id in ids {
                    self.uses.push((id, node, parent));
                }
            }
            false
        }
        fn exit(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) {
            if !doc.is_element(node) {
                return;
            }
            let name = doc.name(node);
            if name == "svg"
                || !style::elems_group("container").contains(&name)
                || doc.child_count(node) != 0
            {
                return;
            }
            if name == "pattern" && !doc.attrs(node).is_empty() {
                return;
            }
            if name == "mask" && doc.has_attr(node, "id") {
                return;
            }
            if doc.is(parent, "switch") {
                return;
            }
            if name == "g"
                && (doc.has_attr(node, "filter")
                    || compute_style(doc, &self.ss, node).get("filter").is_some())
            {
                return;
            }
            doc.detach(node, parent);
            if let Some(id) = doc.attr(node, "id").filter(|v| !v.is_empty()) {
                self.removed.push(id.to_string());
            }
        }
        fn root_exit(&mut self, doc: &mut Doc) {
            let mut seen: Vec<&String> = Vec::new();
            for id in &self.removed {
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id);
                for (uid, node, parent) in &self.uses {
                    if uid == id {
                        doc.detach(*node, *parent);
                    }
                }
            }
        }
    }
    visit(
        doc,
        &mut V {
            ss: stylesheet,
            removed: vec![],
            uses: vec![],
        },
    );
}

pub fn remove_unused_ns(doc: &mut Doc, _: &Params) {
    struct V {
        unused: Vec<String>,
    }
    impl Visitor for V {
        fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
            if !doc.is_element(node) {
                return false;
            }
            if doc.is(node, "svg") && parent == crate::xast::ROOT {
                for name in doc.attrs(node).names() {
                    if let Some(local) = name.strip_prefix("xmlns:")
                        && !self.unused.iter().any(|u| u == local)
                    {
                        self.unused.push(local.to_string());
                    }
                }
            }
            if !self.unused.is_empty() {
                if let Some((ns, _)) = doc.name(node).split_once(':') {
                    self.unused.retain(|u| u != ns);
                }
                for name in doc.attrs(node).names() {
                    if let Some((ns, _)) = name.split_once(':') {
                        self.unused.retain(|u| u != ns);
                    }
                }
            }
            false
        }
        fn exit(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) {
            if doc.is(node, "svg") && parent == crate::xast::ROOT {
                for name in &self.unused {
                    doc.remove_attr(node, &format!("xmlns:{}", name));
                }
            }
        }
    }
    visit(doc, &mut V { unused: vec![] });
}

pub fn sort_attrs(doc: &mut Doc, params: &Params) {
    let default_order = [
        "id", "width", "height", "x", "x1", "x2", "y", "y1", "y2", "cx", "cy", "r", "fill",
        "stroke", "marker", "d", "points",
    ];
    let order: Vec<String> = match params.get("order") {
        Some(Json::Arr(_)) => params.str_list("order"),
        _ => default_order.iter().map(|s| s.to_string()).collect(),
    };
    let front = params
        .get("xmlnsOrder")
        .and_then(Json::as_str)
        .unwrap_or("front")
        == "front";
    let ns_priority = |name: &str| -> i32 {
        if front {
            if name == "xmlns" {
                return 3;
            }
            if name.starts_with("xmlns:") {
                return 2;
            }
        }
        if name.contains(':') { 1 } else { 0 }
    };
    let cmp = |a: &str, b: &str| -> i64 {
        let p = ns_priority(b) - ns_priority(a);
        if p != 0 {
            return p as i64;
        }
        let ap = a.split('-').next().unwrap();
        let bp = b.split('-').next().unwrap();
        if ap != bp {
            let ai = order.iter().position(|o| o == ap);
            let bi = order.iter().position(|o| o == bp);
            if let (Some(ai), Some(bi)) = (ai, bi) {
                return ai as i64 - bi as i64;
            }
            let po = bi.is_some() as i64 - ai.is_some() as i64;
            if po != 0 {
                return po;
            }
        }
        if js_lt(a, b) { -1 } else { 1 }
    };
    visit_elements(doc, |doc, node, _| {
        let attrs = &mut doc.attrs_mut(node).0;
        let mut idx: Vec<usize> = (0..attrs.len()).collect();
        js_sort(&mut idx, |&a, &b| cmp(&attrs[a].0, &attrs[b].0));
        let mut old: Vec<Option<(String, String)>> =
            std::mem::take(attrs).into_iter().map(Some).collect();
        *attrs = idx.into_iter().map(|i| old[i].take().unwrap()).collect();
        false
    });
}

/// JS string `<` (UTF-16 code unit order).
pub fn js_lt(a: &str, b: &str) -> bool {
    a.encode_utf16().lt(b.encode_utf16())
}

pub fn sort_defs_children(doc: &mut Doc, _: &Params) {
    visit_elements(doc, |doc, node, _| {
        if doc.is(node, "defs") {
            let mut freq: Vec<(String, i64)> = Vec::new();
            for &c in doc.children(node) {
                if doc.is_element(c) {
                    let n = doc.name(c);
                    match freq.iter_mut().find(|(k, _)| k == n) {
                        Some(e) => e.1 += 1,
                        None => freq.push((n.to_string(), 1)),
                    }
                }
            }
            let f = |n: &str| freq.iter().find(|(k, _)| k == n).map(|e| e.1);
            let mut kids: Vec<NodeId> = doc.children(node).to_vec();
            {
                let d: &Doc = doc;
                js_sort(&mut kids, |&a, &b| {
                    if !d.is_element(a) || !d.is_element(b) {
                        return 0;
                    }
                    let (an, bn) = (d.name(a), d.name(b));
                    if let (Some(af), Some(bf)) = (f(an), f(bn)) {
                        let c = bf - af;
                        if c != 0 {
                            return c;
                        }
                    }
                    let l = bn.encode_utf16().count() as i64 - an.encode_utf16().count() as i64;
                    if l != 0 {
                        return l;
                    }
                    if an != bn {
                        return if js_lt(bn, an) { -1 } else { 1 };
                    }
                    0
                });
            }
            *doc.children_mut(node) = kids;
        }
        false
    });
}

/// `Array.prototype.sort` as V8 implements it (TimSort). Runs shorter than
/// 64 elements use V8's exact run detection + binary insertion sort, so even
/// inconsistent comparators give V8's result; longer arrays merge runs with a
/// plain stable merge (identical to TimSort for consistent comparators).
pub fn js_sort<T: Copy>(v: &mut [T], mut cmp: impl FnMut(&T, &T) -> i64) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let mut min_run = n;
    let mut r = 0;
    while min_run >= 64 {
        r |= min_run & 1;
        min_run >>= 1;
    }
    min_run += r;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut low = 0;
    while low < n {
        let high = n;
        // CountAndMakeRun
        let mut run = if low + 1 == high {
            1
        } else {
            let desc = cmp(&v[low + 1], &v[low]) < 0;
            let mut len = 2;
            let mut i = low + 2;
            while i < high {
                let o = cmp(&v[i], &v[i - 1]);
                if (desc && o >= 0) || (!desc && o < 0) {
                    break;
                }
                len += 1;
                i += 1;
            }
            if desc {
                v[low..low + len].reverse();
            }
            len
        };
        if run < min_run {
            let forced = min_run.min(n - low);
            // BinaryInsertionSort(low, low + run, low + forced)
            let mut start = if run == 0 { low + 1 } else { low + run };
            while start < low + forced {
                let pivot = v[start];
                let (mut left, mut right) = (low, start);
                while left < right {
                    let mid = left + ((right - left) >> 1);
                    if cmp(&pivot, &v[mid]) < 0 {
                        right = mid;
                    } else {
                        left = mid + 1;
                    }
                }
                v.copy_within(left..start, left + 1);
                v[left] = pivot;
                start += 1;
            }
            run = forced;
        }
        runs.push((low, run));
        low += run;
    }
    // merge runs left to right (stable)
    while runs.len() > 1 {
        let (a0, al) = runs[0];
        let (_, bl) = runs[1];
        let left: Vec<T> = v[a0..a0 + al].to_vec();
        let right: Vec<T> = v[a0 + al..a0 + al + bl].to_vec();
        let (mut i, mut j, mut k) = (0, 0, a0);
        while i < left.len() && j < right.len() {
            if cmp(&right[j], &left[i]) < 0 {
                v[k] = right[j];
                j += 1;
            } else {
                v[k] = left[i];
                i += 1;
            }
            k += 1;
        }
        for &x in &left[i..] {
            v[k] = x;
            k += 1;
        }
        for &x in &right[j..] {
            v[k] = x;
            k += 1;
        }
        runs[1] = (a0, al + bl);
        runs.remove(0);
    }
}

pub fn remove_desc(doc: &mut Doc, params: &Params) {
    let any = params.bool("removeAny", false);
    visit_elements(doc, |doc, node, parent| {
        if doc.is(node, "desc") {
            let first = doc.children(node).first().copied();
            let standard = first.is_some_and(|c| matches!(doc.kind(c), Kind::Text(v) if v.starts_with("Created with") || v.starts_with("Created using")));
            if any || doc.child_count(node) == 0 || standard {
                doc.detach(node, parent);
            }
        }
        false
    });
}
