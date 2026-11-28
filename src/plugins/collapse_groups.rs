use super::Params;
use crate::collections::INHERITABLE_ATTRS;
use crate::style::{Stylesheet, collect_stylesheet, compute_style, elems_group};
use crate::xast::{Attrs, Doc, Kind, NodeId, ROOT, Visitor, visit};

fn has_animated_attr(doc: &Doc, node: NodeId, name: &str) -> bool {
    if doc.is_element(node) {
        if elems_group("animation").contains(&doc.name(node))
            && doc.attr(node, "attributeName") == Some(name)
        {
            return true;
        }
        for &c in doc.children(node) {
            if has_animated_attr(doc, c, name) {
                return true;
            }
        }
    }
    false
}

struct V {
    ss: Stylesheet,
}

impl Visitor for V {
    fn exit(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) {
        if parent == ROOT || doc.is(parent, "switch") {
            return;
        }
        if !doc.is(node, "g") || doc.child_count(node) == 0 {
            return;
        }
        if !doc.attrs(node).is_empty() && doc.child_count(node) == 1 {
            let first = doc.children(node)[0];
            let has_filter = doc.attr(node, "filter").is_some_and(|v| !v.is_empty())
                || compute_style(doc, &self.ss, node).get("filter").is_some();
            let na = doc.attrs(node);
            if doc.is_element(first)
                && !doc.has_attr(first, "id")
                && !has_filter
                && (!na.has("class") || !doc.has_attr(first, "class"))
                && ((!na.has("clip-path") && !na.has("mask"))
                    || (doc.is(first, "g")
                        && !na.has("transform")
                        && !doc.has_attr(first, "transform")))
            {
                let mut new_attrs = doc.attrs(first).clone();
                for (name, value) in doc.attrs(node).0.clone() {
                    if has_animated_attr(doc, first, &name) {
                        return;
                    }
                    match new_attrs.get(&name).map(|s| s.to_string()) {
                        None => new_attrs.set(&name, value),
                        Some(cur) => {
                            if name == "transform" {
                                new_attrs.set(&name, format!("{} {}", value, cur));
                            } else if cur == "inherit" {
                                new_attrs.set(&name, value);
                            } else if !INHERITABLE_ATTRS.contains(&name.as_str()) && cur != value {
                                return;
                            }
                        }
                    }
                }
                *doc.attrs_mut(node) = Attrs::default();
                *doc.attrs_mut(first) = new_attrs;
            }
        }
        if doc.attrs(node).is_empty() {
            for &c in doc.children(node) {
                if let Kind::Element { name, .. } = doc.kind(c)
                    && elems_group("animation").contains(&name.as_str())
                {
                    return;
                }
            }
            let kids = doc.children(node).to_vec();
            if let Some(index) = doc.children(parent).iter().position(|&c| c == node) {
                doc.splice(parent, index, 1, &kids);
            }
        }
    }
}

pub fn collapse_groups(doc: &mut Doc, _: &Params) {
    let ss = collect_stylesheet(doc);
    visit(doc, &mut V { ss });
}
