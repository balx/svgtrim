use super::Params;
use super::path_utils::{Prepared, intersects_prepared, js2path, put_path, take_path};
use crate::path::PathItem;
use crate::style::{Computed, Stylesheet, collect_stylesheet, compute_style};
use crate::tools::includes_url_reference;
use crate::xast::{Doc, NodeId, Visitor, visit};

struct V {
    ss: Stylesheet,
    force: bool,
    precision: i32,
    no_space: bool,
}

fn is_mergeable_path(doc: &Doc, n: NodeId) -> bool {
    doc.is(n, "path") && doc.child_count(n) == 0 && doc.has_attr(n, "d")
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, _p: NodeId) -> bool {
        if !doc.is_element(node) || doc.child_count(node) <= 1 {
            return false;
        }
        let children = doc.children(node).to_vec();
        let mut remove: Vec<NodeId> = Vec::new();
        let mut prev_child = children[0];
        let mut prev_data: Option<Vec<PathItem>> = None;
        let mut prev_prep: Option<Prepared> = None;
        let (precision, no_space) = (self.precision, self.no_space);
        let update = |doc: &mut Doc, child: NodeId, data: &mut Option<Vec<PathItem>>| {
            if let Some(d) = data.take() {
                js2path(doc, child, d, Some(precision), no_space);
            }
        };
        for &child in &children[1..] {
            if !is_mergeable_path(doc, prev_child) {
                if prev_data.is_some() && doc.is_element(prev_child) {
                    update(doc, prev_child, &mut prev_data);
                }
                prev_child = child;
                continue;
            }
            if !is_mergeable_path(doc, child) {
                update(doc, prev_child, &mut prev_data);
                prev_child = child;
                continue;
            }
            let cs = compute_style(doc, &self.ss, child);
            let has_url = |n: &str| matches!(cs.get(n).map(|c| &c.value), Some(Computed::Static(v)) if includes_url_reference(v));
            if [
                "marker-start",
                "marker-mid",
                "marker-end",
                "clip-path",
                "mask",
                "mask-image",
            ]
            .iter()
            .any(|n| cs.get(n).is_some())
                || ["fill", "filter", "stroke"].iter().any(|n| has_url(n))
            {
                update(doc, prev_child, &mut prev_data);
                prev_child = child;
                continue;
            }
            let ca = doc.attrs(child);
            let pa = doc.attrs(prev_child);
            if ca.len() != pa.len() || ca.iter().any(|(n, v)| n != "d" && pa.get(n) != Some(v)) {
                update(doc, prev_child, &mut prev_data);
                prev_child = child;
                continue;
            }
            let has_prev = prev_data.is_some();
            let current = take_path(doc, child);
            let mut pd = match prev_data.take() {
                Some(d) => d,
                None => take_path(doc, prev_child),
            };
            let mut cur_prep = Prepared::new(&current);
            let mut pp = match prev_prep.take() {
                Some(p) if has_prev => p,
                _ => Prepared::new(&pd),
            };
            if self.force || !intersects_prepared(&mut pp, &mut cur_prep) {
                // svgo pushes into prevChild's cached array; it stays out of the
                // cache until written back by js2path
                let starts_absolute = current.first().is_some_and(|i| i.command == 'M');
                pd.extend(current);
                if starts_absolute {
                    pp.append(cur_prep);
                } else {
                    pp = Prepared::new(&pd);
                }
                prev_prep = Some(pp);
                prev_data = Some(pd);
                remove.push(child);
                continue;
            }
            if has_prev {
                js2path(doc, prev_child, pd, Some(precision), no_space);
            } else {
                put_path(doc, prev_child, pd);
            }
            put_path(doc, child, current);
            prev_child = child;
            prev_data = None;
        }
        if prev_data.is_some() && doc.is_element(prev_child) {
            update(doc, prev_child, &mut prev_data);
        }
        if !remove.is_empty() {
            let kept: Vec<NodeId> = doc
                .children(node)
                .iter()
                .copied()
                .filter(|c| !remove.contains(c))
                .collect();
            doc.replace_children(node, kept);
        }
        false
    }
}

pub fn merge_paths(doc: &mut Doc, p: &Params) {
    let ss = collect_stylesheet(doc);
    visit(
        doc,
        &mut V {
            ss,
            force: p.bool("force", false),
            precision: p.num("floatPrecision").unwrap_or(3.0) as i32,
            no_space: p.bool("noSpaceAfterFlags", false),
        },
    );
}
