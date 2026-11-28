use super::Params;
use crate::style::{
    Computed, ComputedStyles, Stylesheet, collect_stylesheet, compute_style, elems_group,
};
use crate::tools::has_scripts;
use crate::xast::{Doc, NodeId, ROOT, Visitor, visit, walk_elements};

struct V {
    ss: Stylesheet,
    stroke: bool,
    fill: bool,
    remove_none: bool,
}

fn st<'a>(s: &'a ComputedStyles, n: &str) -> Option<&'a Computed> {
    s.get(n).map(|c| &c.value)
}

fn is_static(c: Option<&Computed>, v: &str) -> bool {
    matches!(c, Some(Computed::Static(x)) if x == v)
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if doc.has_attr(node, "id") {
            return true;
        }
        if !elems_group("shape").contains(&doc.name(node)) {
            return false;
        }
        let cs = compute_style(doc, &self.ss, node);
        let stroke = st(&cs, "stroke");
        let stroke_opacity = st(&cs, "stroke-opacity");
        let stroke_width = st(&cs, "stroke-width");
        let marker_end = st(&cs, "marker-end");
        let fill = st(&cs, "fill");
        let fill_opacity = st(&cs, "fill-opacity");
        let ps = if parent != ROOT && doc.is_element(parent) {
            Some(compute_style(doc, &self.ss, parent))
        } else {
            None
        };
        let parent_stroke = ps.as_ref().and_then(|p| st(p, "stroke"));
        if self.stroke
            && (stroke.is_none()
                || is_static(stroke, "none")
                || is_static(stroke_opacity, "0")
                || is_static(stroke_width, "0"))
            && (is_static(stroke_width, "0") || marker_end.is_none())
        {
            for name in doc.attrs(node).names() {
                if name.starts_with("stroke") {
                    doc.remove_attr(node, &name);
                }
            }
            if matches!(parent_stroke, Some(Computed::Static(v)) if v != "none") {
                doc.set_attr(node, "stroke", "none");
            }
        }
        if self.fill && (is_static(fill, "none") || is_static(fill_opacity, "0")) {
            for name in doc.attrs(node).names() {
                if name.starts_with("fill-") {
                    doc.remove_attr(node, &name);
                }
            }
            if fill.is_none() || matches!(fill, Some(Computed::Static(v)) if v != "none") {
                doc.set_attr(node, "fill", "none");
            }
        }
        if self.remove_none
            && (stroke.is_none() || doc.attr(node, "stroke") == Some("none"))
            && (is_static(fill, "none") || doc.attr(node, "fill") == Some("none"))
        {
            doc.detach(node, parent);
        }
        false
    }
}

pub fn remove_useless_stroke_and_fill(doc: &mut Doc, p: &Params) {
    let mut deopt = false;
    walk_elements(doc, ROOT, &mut |n, _| {
        if doc.is(n, "style") || has_scripts(doc, n) {
            deopt = true;
        }
        false
    });
    if deopt {
        return;
    }
    let ss = collect_stylesheet(doc);
    visit(
        doc,
        &mut V {
            ss,
            stroke: p.bool("stroke", true),
            fill: p.bool("fill", true),
            remove_none: p.bool("removeNone", false),
        },
    );
}
