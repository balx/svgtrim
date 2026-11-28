use super::Params;
use crate::css::csso::{self, Comments, MinifyOptions, Usage};
use crate::json::Json;
use crate::tools::has_scripts;
use crate::xast::{Doc, Kind, NodeId, Visitor, visit};

struct V {
    style_elements: Vec<(NodeId, NodeId)>,
    with_style: Vec<NodeId>,
    tags: OrderedSet,
    ids: OrderedSet,
    classes: OrderedSet,
    deopt: bool,
}

/// Insertion-ordered set (JS `Set` + `Array.from`).
#[derive(Default)]
struct OrderedSet {
    seen: std::collections::HashSet<String>,
    list: Vec<String>,
}

fn add(set: &mut OrderedSet, v: &str) {
    if !set.seen.contains(v) {
        set.seen.insert(v.to_string());
        set.list.push(v.to_string());
    }
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if has_scripts(doc, node) {
            self.deopt = true;
        }
        add(&mut self.tags, doc.name(node));
        if let Some(id) = doc.attr(node, "id") {
            add(&mut self.ids, id);
        }
        if let Some(c) = doc.attr(node, "class") {
            // JS `split(/\s+/)` keeps empty leading/trailing parts
            let mut parts: Vec<&str> = Vec::new();
            let mut cur = 0;
            let mut it = c.char_indices().peekable();
            while let Some((i, ch)) = it.next() {
                if crate::js::is_space(ch) {
                    parts.push(&c[cur..i]);
                    let mut end = i + ch.len_utf8();
                    while let Some(&(j, n)) = it.peek() {
                        if crate::js::is_space(n) {
                            end = j + n.len_utf8();
                            it.next();
                        } else {
                            break;
                        }
                    }
                    cur = end;
                }
            }
            parts.push(&c[cur..]);
            for p in parts {
                add(&mut self.classes, p);
            }
        }
        if doc.is(node, "style") && doc.child_count(node) != 0 {
            self.style_elements.push((node, parent));
        } else if doc.has_attr(node, "style") {
            self.with_style.push(node);
        }
        false
    }
}

pub fn options_from(p: &Params) -> MinifyOptions {
    let mut o = MinifyOptions::default();
    if let Some(r) = p.get("restructure") {
        o.restructure = r.truthy();
    }
    if let Some(f) = p.get("forceMediaMerge") {
        o.force_media_merge = f.truthy();
    }
    if let Some(c) = p.get("comments") {
        o.comments = match c {
            Json::Bool(true) => Comments::Exclamation,
            Json::Str(s) if s == "exclamation" => Comments::Exclamation,
            Json::Str(s) if s == "first-exclamation" => Comments::FirstExclamation,
            _ => Comments::None,
        };
    }
    o
}

pub fn minify_styles(doc: &mut Doc, p: &Params) {
    let (mut tags_on, mut ids_on, mut classes_on, mut force) = (true, true, true, false);
    match p.get("usage") {
        Some(Json::Bool(b)) => {
            tags_on = *b;
            ids_on = *b;
            classes_on = *b;
        }
        Some(u @ Json::Obj(_)) => {
            let f = |k: &str| {
                u.get(k)
                    .is_none_or(|v| matches!(v, Json::Null) || v.truthy())
            };
            tags_on = f("tags");
            ids_on = f("ids");
            classes_on = f("classes");
            force = u.get("force").is_some_and(|v| v.truthy());
        }
        _ => {}
    }
    let o = options_from(p);
    let mut v = V {
        style_elements: vec![],
        with_style: vec![],
        tags: OrderedSet::default(),
        ids: OrderedSet::default(),
        classes: OrderedSet::default(),
        deopt: false,
    };
    visit(doc, &mut v);
    let mut usage = Usage {
        tags: None,
        ids: None,
        classes: None,
    };
    if !v.deopt || force {
        if tags_on {
            usage.tags = Some(v.tags.list.clone());
        }
        if ids_on {
            usage.ids = Some(v.ids.list.clone());
        }
        if classes_on {
            usage.classes = Some(v.classes.list.clone());
        }
    }
    for (node, parent) in v.style_elements {
        let Some(&first) = doc.children(node).first() else {
            continue;
        };
        let Some(css) = doc.text_value(first).map(String::from) else {
            continue;
        };
        let minified = match csso::minify(&css, Some(&usage), o) {
            Ok(m) => m,
            Err(e) => {
                doc.error = Some(e);
                return;
            }
        };
        if minified.is_empty() {
            doc.detach(node, parent);
            continue;
        }
        doc.nodes[first].kind = if css.contains('>') || css.contains('<') {
            Kind::Cdata(minified)
        } else {
            Kind::Text(minified)
        };
    }
    // minifyBlock is a pure function of the text; Inkscape files repeat styles a lot
    let mut cache: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for node in v.with_style {
        let style = doc.attr(node, "style").unwrap_or("").to_string();
        let m = match cache.get(&style) {
            Some(m) => m.clone(),
            None => match csso::minify_block(&style, o) {
                Ok(m) => {
                    cache.insert(style, m.clone());
                    m
                }
                Err(e) => {
                    doc.error = Some(e);
                    return;
                }
            },
        };
        doc.set_attr(node, "style", m);
    }
}
