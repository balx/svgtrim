use super::Params;
use crate::collections::{
    ATTRS_GROUPS, ATTRS_GROUPS_DEFAULTS, ELEMS, ELEMS_GROUPS,
    PRESENTATION_NON_INHERITABLE_GROUP_ATTRS,
};
use crate::js;
use crate::style::{
    Computed, Stylesheet, collect_stylesheet, compute_style, includes_attr_selector,
};
use crate::xast::{Doc, Kind, NodeId, ROOT, Visitor, visit};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

struct ElemInfo {
    children: HashSet<&'static str>,
    attrs: HashSet<&'static str>,
    defaults: HashMap<&'static str, &'static str>,
}

fn info() -> &'static HashMap<&'static str, ElemInfo> {
    static M: OnceLock<HashMap<&'static str, ElemInfo>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = HashMap::new();
        for (name, cfg) in ELEMS {
            let mut children: HashSet<&str> = cfg.content.iter().copied().collect();
            for g in cfg.content_groups {
                if let Some((_, els)) = ELEMS_GROUPS.iter().find(|(n, _)| n == g) {
                    children.extend(els.iter().copied());
                }
            }
            let mut attrs: HashSet<&str> = cfg.attrs.iter().copied().collect();
            let mut defaults: HashMap<&str, &str> = cfg.defaults.iter().copied().collect();
            for g in cfg.attrs_groups {
                if let Some((_, a)) = ATTRS_GROUPS.iter().find(|(n, _)| n == g) {
                    attrs.extend(a.iter().copied());
                }
                if let Some((_, d)) = ATTRS_GROUPS_DEFAULTS.iter().find(|(n, _)| n == g) {
                    defaults.extend(d.iter().copied());
                }
            }
            m.insert(
                *name,
                ElemInfo {
                    children,
                    attrs,
                    defaults,
                },
            );
        }
        m
    })
}

/// `value.replace(/\s*standalone\s*=\s*(["'])no\1/, '')`
fn strip_standalone(v: &str) -> String {
    let mut from = 0;
    while let Some(off) = v[from..].find("standalone") {
        let k = from + off;
        from = k + 1;
        let rest = js::trim_start(&v[k + 10..]);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = js::trim_start(rest);
        let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        if !rest[1..].starts_with("no") || !rest[3..].starts_with(q) {
            continue;
        }
        let end = v.len() - rest.len() + 4;
        let ws_start = v[..k].trim_end_matches(js::is_space).len();
        return format!("{}{}", &v[..ws_start], &v[end..]);
    }
    v.to_string()
}

struct V {
    ss: Stylesheet,
    unknown_content: bool,
    unknown_attrs: bool,
    default_attrs: bool,
    default_markup: bool,
    useless_overrides: bool,
    keep_data: bool,
    keep_aria: bool,
    keep_role: bool,
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if let Kind::Instruction { value, .. } = &doc.nodes[node].kind {
            if self.default_markup {
                let nv = strip_standalone(value);
                if let Kind::Instruction { value, .. } = &mut doc.nodes[node].kind {
                    *value = nv;
                }
            }
            return false;
        }
        if !doc.is_element(node) {
            return false;
        }
        let name = doc.name(node).to_string();
        if name.contains(':') {
            return false;
        }
        if name == "foreignObject" {
            return true;
        }
        let info = info();
        if self.unknown_content && parent != ROOT && doc.is_element(parent) {
            let allowed = info.get(doc.name(parent)).map(|i| &i.children);
            match allowed {
                None => {
                    if !info.contains_key(name.as_str()) {
                        doc.detach(node, parent);
                        return false;
                    }
                }
                Some(a) if a.is_empty() => {
                    if !info.contains_key(name.as_str()) {
                        doc.detach(node, parent);
                        return false;
                    }
                }
                Some(a) => {
                    if !a.contains(name.as_str()) {
                        doc.detach(node, parent);
                        return false;
                    }
                }
            }
        }
        let ei = info.get(name.as_str());
        let parent_style = if parent != ROOT && doc.is_element(parent) {
            Some(compute_style(doc, &self.ss, parent))
        } else {
            None
        };
        for (aname, value) in doc.attrs(node).0.clone() {
            if self.keep_data && aname.starts_with("data-") {
                continue;
            }
            if self.keep_aria && aname.starts_with("aria-") {
                continue;
            }
            if self.keep_role && aname == "role" {
                continue;
            }
            if aname == "xmlns" {
                continue;
            }
            if let Some((prefix, _)) = aname.split_once(':')
                && prefix != "xml"
                && prefix != "xlink"
            {
                continue;
            }
            if self.unknown_attrs
                && let Some(ei) = ei
                && !ei.attrs.contains(aname.as_str())
            {
                doc.remove_attr(node, &aname);
            }
            if self.default_attrs
                && !doc.has_attr(node, "id")
                && let Some(ei) = ei
                && ei.defaults.get(aname.as_str()) == Some(&value.as_str())
                && parent_style
                    .as_ref()
                    .is_none_or(|s| s.get(&aname).is_none())
                && !self
                    .ss
                    .rules
                    .iter()
                    .any(|r| includes_attr_selector(&r.selector, &aname, None, false))
            {
                doc.remove_attr(node, &aname);
            }
            if self.useless_overrides
                && !doc.has_attr(node, "id")
                && let Some(s) = parent_style.as_ref().and_then(|s| s.get(&aname))
                && !PRESENTATION_NON_INHERITABLE_GROUP_ATTRS.contains(&aname.as_str())
                && s.value == Computed::Static(value.clone())
            {
                doc.remove_attr(node, &aname);
            }
        }
        false
    }
}

pub fn remove_unknowns_and_defaults(doc: &mut Doc, p: &Params) {
    let ss = collect_stylesheet(doc);
    visit(
        doc,
        &mut V {
            ss,
            unknown_content: p.bool("unknownContent", true),
            unknown_attrs: p.bool("unknownAttrs", true),
            default_attrs: p.bool("defaultAttrs", true),
            default_markup: p.bool("defaultMarkupDeclarations", true),
            useless_overrides: p.bool("uselessOverrides", true),
            keep_data: p.bool("keepDataAttrs", true),
            keep_aria: p.bool("keepAriaAttrs", true),
            keep_role: p.bool("keepRoleAttr", false),
        },
    );
}
