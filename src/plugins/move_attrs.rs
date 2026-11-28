use super::Params;
use super::basic::visit_elements;
use crate::collections::{INHERITABLE_ATTRS, PATH_ELEMS, REFERENCES_PROPS};
use crate::tools::includes_url_reference;
use crate::xast::{Doc, NodeId, ROOT, Visitor, visit, walk_elements};

pub fn move_elems_attrs_to_group(doc: &mut Doc, _: &Params) {
    let mut has_style = false;
    walk_elements(doc, ROOT, &mut |n, _| {
        if doc.is(n, "style") {
            has_style = true;
        }
        false
    });
    struct V {
        deopt: bool,
    }
    impl Visitor for V {
        fn exit(&mut self, doc: &mut Doc, node: NodeId, _p: NodeId) {
            if !doc.is(node, "g") || doc.child_count(node) <= 1 || self.deopt {
                return;
            }
            let mut common: Vec<(String, String)> = Vec::new();
            let mut initial = true;
            let mut every_path = true;
            for &c in doc.children(node) {
                if !doc.is_element(c) {
                    continue;
                }
                if !PATH_ELEMS.contains(&doc.name(c)) {
                    every_path = false;
                }
                if initial {
                    initial = false;
                    for (n, v) in doc.attrs(c).iter() {
                        if INHERITABLE_ATTRS.contains(&n) {
                            common.push((n.to_string(), v.to_string()));
                        }
                    }
                } else {
                    common.retain(|(n, v)| doc.attr(c, n) == Some(v.as_str()));
                }
            }
            if doc.has_attr(node, "filter")
                || doc.has_attr(node, "clip-path")
                || doc.has_attr(node, "mask")
                || every_path
            {
                common.retain(|(n, _)| n != "transform");
            }
            for (n, v) in &common {
                if n == "transform" {
                    let nv = match doc.attr(node, "transform") {
                        Some(t) => format!("{} {}", t, v),
                        None => v.clone(),
                    };
                    doc.set_attr(node, "transform", nv);
                } else {
                    doc.set_attr(node, n, v.clone());
                }
            }
            for c in doc.children(node).to_vec() {
                if doc.is_element(c) {
                    for (n, _) in &common {
                        doc.remove_attr(c, n);
                    }
                }
            }
        }
    }
    visit(doc, &mut V { deopt: has_style });
}

pub fn move_group_attrs_to_elems(doc: &mut Doc, _: &Params) {
    visit_elements(doc, |doc, node, _| {
        if doc.is(node, "g")
            && doc.child_count(node) != 0
            && doc.has_attr(node, "transform")
            && !doc
                .attrs(node)
                .iter()
                .any(|(n, v)| REFERENCES_PROPS.contains(&n) && includes_url_reference(v))
            && doc.children(node).iter().all(|&c| {
                doc.is_element(c)
                    && (PATH_ELEMS.contains(&doc.name(c)) || doc.is(c, "g") || doc.is(c, "text"))
                    && !doc.has_attr(c, "id")
            })
        {
            let value = doc.attr(node, "transform").unwrap().to_string();
            for c in doc.children(node).to_vec() {
                let nv = match doc.attr(c, "transform") {
                    Some(t) => format!("{} {}", value, t),
                    None => value.clone(),
                };
                doc.set_attr(c, "transform", nv);
            }
            doc.remove_attr(node, "transform");
        }
        false
    });
}
