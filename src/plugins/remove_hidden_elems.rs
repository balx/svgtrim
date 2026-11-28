use super::Params;
use crate::css::select;
use crate::path::parse_path_data;
use crate::style::{Computed, Stylesheet, collect_stylesheet, compute_style, elems_group};
use crate::tools::{find_references, has_scripts};
use crate::xast::{Doc, NodeId, Visitor, visit};
use std::collections::HashSet;

struct Opts {
    is_hidden: bool,
    display_none: bool,
    circle_r0: bool,
    ellipse_rx0: bool,
    ellipse_ry0: bool,
    rect_width0: bool,
    rect_height0: bool,
    pattern_width0: bool,
    pattern_height0: bool,
    image_width0: bool,
    image_height0: bool,
    path_empty_d: bool,
    polyline_empty: bool,
    polygon_empty: bool,
}

struct State {
    ss: Stylesheet,
    o: Opts,
    non_rendered: Vec<(NodeId, NodeId)>,
    removed_def_ids: Vec<String>,
    all_defs: Vec<(NodeId, NodeId)>,
    all_refs: HashSet<String>,
    refs_by_id: Vec<(String, NodeId, NodeId)>,
    deopt: bool,
}

impl State {
    fn remove(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) {
        if let Some(id) = doc.attr(node, "id")
            && doc.is(parent, "defs")
            && !self.removed_def_ids.iter().any(|x| x == id)
        {
            self.removed_def_ids.push(id.to_string());
        }
        doc.detach(node, parent);
    }

    fn can_remove(&self, doc: &Doc, node: NodeId) -> bool {
        if let Some(id) = doc.attr(node, "id")
            && self.all_refs.contains(id)
        {
            return false;
        }
        doc.children(node)
            .iter()
            .all(|&c| !doc.is_element(c) || self.can_remove(doc, c))
    }
}

struct Pre<'a>(&'a mut State, bool);
impl Visitor for Pre<'_> {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if elems_group("nonRendering").contains(&doc.name(node)) {
            self.0.non_rendered.push((node, parent));
            return true;
        }
        let cs = compute_style(doc, &self.0.ss, node);
        if self.1
            && cs
                .get("opacity")
                .is_some_and(|c| c.value == Computed::Static("0".into()))
        {
            if doc.is(node, "path") {
                self.0.non_rendered.push((node, parent));
                return true;
            }
            self.0.remove(doc, node, parent);
        }
        false
    }
}

impl Visitor for State {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if (doc.is(node, "style") && doc.child_count(node) != 0) || has_scripts(doc, node) {
            self.deopt = true;
            return false;
        }
        if doc.is(node, "defs") {
            self.all_defs.push((node, parent));
        }
        if doc.is(node, "use") {
            for (attr, value) in doc.attrs(node).iter() {
                if attr != "href" && !attr.ends_with(":href") {
                    continue;
                }
                let id: String = value.chars().skip(1).collect();
                self.refs_by_id.push((id, node, parent));
            }
        }
        let name = doc.name(node).to_string();
        let empty = doc.child_count(node) == 0;
        let a = |n: &str| doc.attr(node, n);
        let o = &self.o;
        if (o.circle_r0 && name == "circle" && empty && a("r") == Some("0"))
            || (o.ellipse_rx0 && name == "ellipse" && empty && a("rx") == Some("0"))
            || (o.ellipse_ry0 && name == "ellipse" && empty && a("ry") == Some("0"))
            || (o.rect_width0 && name == "rect" && empty && a("width") == Some("0"))
            || (o.rect_height0
                && o.rect_width0
                && name == "rect"
                && empty
                && a("height") == Some("0"))
            || (o.pattern_width0 && name == "pattern" && a("width") == Some("0"))
            || (o.pattern_height0 && name == "pattern" && a("height") == Some("0"))
            || (o.image_width0 && name == "image" && a("width") == Some("0"))
            || (o.image_height0 && name == "image" && a("height") == Some("0"))
            || (o.polyline_empty && name == "polyline" && a("points").is_none())
            || (o.polygon_empty && name == "polygon" && a("points").is_none())
        {
            self.remove(doc, node, parent);
            return false;
        }
        let cs = compute_style(doc, &self.ss, node);
        if self.o.is_hidden
            && cs.static_value("visibility") == Some("hidden")
            && select::select_one(doc, node, &select::parse("[visibility=visible]").unwrap())
                .is_none()
        {
            self.remove(doc, node, parent);
            return false;
        }
        if self.o.display_none && cs.static_value("display") == Some("none") && name != "marker" {
            self.remove(doc, node, parent);
            return false;
        }
        if self.o.path_empty_d && name == "path" {
            let Some(d) = doc.attr(node, "d") else {
                self.remove(doc, node, parent);
                return false;
            };
            let pd = parse_path_data(d);
            if pd.is_empty()
                || (pd.len() == 1
                    && cs.get("marker-start").is_none()
                    && cs.get("marker-end").is_none())
            {
                self.remove(doc, node, parent);
                return false;
            }
        }
        let found: Result<Vec<Vec<String>>, String> = doc
            .attrs(node)
            .iter()
            .map(|(n, v)| find_references(n, v))
            .collect();
        match found {
            Ok(ids) => self.all_refs.extend(ids.into_iter().flatten()),
            Err(e) => {
                doc.error = Some(e);
                return true;
            }
        }
        false
    }

    fn root_exit(&mut self, doc: &mut Doc) {
        for id in self.removed_def_ids.clone() {
            for (rid, node, parent) in self.refs_by_id.clone() {
                if rid == id {
                    doc.detach(node, parent);
                }
            }
        }
        if !self.deopt {
            for (node, parent) in self.non_rendered.clone() {
                if self.can_remove(doc, node) {
                    doc.detach(node, parent);
                }
            }
        }
        for (node, parent) in self.all_defs.clone() {
            if doc.child_count(node) == 0 {
                doc.detach(node, parent);
            }
        }
    }
}

pub fn remove_hidden_elems(doc: &mut Doc, p: &Params) {
    let ss = collect_stylesheet(doc);
    let o = Opts {
        is_hidden: p.bool("isHidden", true),
        display_none: p.bool("displayNone", true),
        circle_r0: p.bool("circleR0", true),
        ellipse_rx0: p.bool("ellipseRX0", true),
        ellipse_ry0: p.bool("ellipseRY0", true),
        rect_width0: p.bool("rectWidth0", true),
        rect_height0: p.bool("rectHeight0", true),
        pattern_width0: p.bool("patternWidth0", true),
        pattern_height0: p.bool("patternHeight0", true),
        image_width0: p.bool("imageWidth0", true),
        image_height0: p.bool("imageHeight0", true),
        path_empty_d: p.bool("pathEmptyD", true),
        polyline_empty: p.bool("polylineEmptyPoints", true),
        polygon_empty: p.bool("polygonEmptyPoints", true),
    };
    let opacity0 = p.bool("opacity0", true);
    let mut st = State {
        ss,
        o,
        non_rendered: vec![],
        removed_def_ids: vec![],
        all_defs: vec![],
        all_refs: HashSet::new(),
        refs_by_id: vec![],
        deopt: false,
    };
    visit(doc, &mut Pre(&mut st, opacity0));
    visit(doc, &mut st);
}
