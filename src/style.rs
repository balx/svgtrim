//! Port of svgo's lib/style.js (stylesheet collection and computed styles).

use crate::collections::{
    ATTRS_GROUPS, ELEMS, ELEMS_GROUPS, ElemConfig, INHERITABLE_ATTRS,
    PRESENTATION_NON_INHERITABLE_GROUP_ATTRS,
};
use crate::css::generator::{Flavor, generate};
use crate::css::parser::{self, Context, Important, Node, Options};
use crate::css::select;
use crate::xast::{Doc, Kind, NodeId, ROOT, parents_snapshot};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

pub fn elem_config(name: &str) -> Option<&'static ElemConfig> {
    static M: OnceLock<HashMap<&'static str, &'static ElemConfig>> = OnceLock::new();
    M.get_or_init(|| ELEMS.iter().map(|(n, c)| (*n, c)).collect())
        .get(name)
        .copied()
}

pub fn elems_group(name: &str) -> &'static [&'static str] {
    ELEMS_GROUPS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
        .unwrap_or(&[])
}

pub fn is_presentation(name: &str) -> bool {
    static S: OnceLock<std::collections::HashSet<&'static str>> = OnceLock::new();
    S.get_or_init(|| {
        ATTRS_GROUPS
            .iter()
            .find(|(n, _)| *n == "presentation")
            .unwrap()
            .1
            .iter()
            .copied()
            .collect()
    })
    .contains(name)
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

pub struct Rule {
    pub specificity: [u32; 3],
    pub dynamic: bool,
    pub selector: String,
    pub parsed: Result<select::Selector, String>,
    pub declarations: Rc<Vec<Decl>>,
}

pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub parents: Vec<Option<NodeId>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Computed {
    Static(String),
    Dynamic,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    pub value: Computed,
    pub inherited: bool,
}

/// Small ordered map name -> computed style.
#[derive(Default, Debug)]
pub struct ComputedStyles(pub Vec<(String, ComputedStyle)>);

impl ComputedStyles {
    pub fn get(&self, name: &str) -> Option<&ComputedStyle> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }
    fn set(&mut self, name: &str, v: ComputedStyle) {
        if let Some(slot) = self.0.iter_mut().find(|(n, _)| n == name) {
            slot.1 = v;
        } else {
            self.0.push((name.to_string(), v));
        }
    }
    /// Static value, if the style is static.
    pub fn static_value(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(ComputedStyle {
                value: Computed::Static(v),
                ..
            }) => Some(v),
            _ => None,
        }
    }
}

/// csso `syntax.specificity` on a css-tree Selector node.
pub fn specificity(selector: &Node) -> [u32; 3] {
    let (mut a, mut b, mut c) = (0, 0, 0);
    let Some(children) = selector.children() else {
        return [0, 0, 0];
    };
    for node in children {
        match node {
            Node::IdSelector(_) => a += 1,
            Node::ClassSelector(_) | Node::AttributeSelector { .. } => b += 1,
            Node::PseudoClassSelector { name, children } => match name.to_lowercase().as_str() {
                "not" | "has" | "is" | "matches" | "-webkit-any" | "-moz-any" => {
                    let s = children
                        .as_ref()
                        .and_then(|c| c.first())
                        .map(max_list_specificity)
                        .unwrap_or([0, 0, 0]);
                    a += s[0];
                    b += s[1];
                    c += s[2];
                }
                "where" => {}
                "before" | "after" | "first-line" | "first-letter" => c += 1,
                _ => b += 1,
            },
            Node::TypeSelector(n) => {
                if !n.ends_with('*') {
                    c += 1
                }
            }
            Node::PseudoElementSelector { .. } => c += 1,
            _ => {}
        }
    }
    [a, b, c]
}

fn max_list_specificity(list: &Node) -> [u32; 3] {
    let parsed;
    let list = match list {
        Node::Raw(v) => {
            parsed = parser::parse(
                v,
                Context::SelectorList,
                Options {
                    legacy: true,
                    ..Default::default()
                },
            );
            match &parsed {
                Some(p) => p,
                None => return [0, 0, 0],
            }
        }
        n => n,
    };
    let mut result = [0, 0, 0];
    for s in list.children().map(|c| c.as_slice()).unwrap_or(&[]) {
        let sp = specificity(s);
        // maxSpecificity(specificity(node), result)
        for i in 0..3 {
            if sp[i] != result[i] {
                if sp[i] > result[i] {
                    result = sp;
                }
                break;
            }
        }
    }
    result
}

pub fn compare_specificity(a: &[u32; 3], b: &[u32; 3]) -> std::cmp::Ordering {
    a.cmp(b)
}

fn declarations_of(block: &Node) -> Vec<Decl> {
    let mut out = Vec::new();
    if let Some(children) = block.children() {
        for n in children {
            if let Node::Declaration {
                important,
                property,
                value,
            } = n
            {
                out.push(Decl {
                    name: property.clone(),
                    value: generate(value, Flavor::CssTree),
                    important: *important == Important::Yes,
                });
            }
        }
    }
    out
}

fn remove_pseudo_classes(node: &mut Node) {
    if let Some(children) = node.children_mut() {
        children.retain(|c| !matches!(c, Node::PseudoClassSelector { .. }));
        for c in children.iter_mut() {
            remove_pseudo_classes(c);
        }
    }
    if let Node::AttributeSelector { value: Some(v), .. } = node {
        remove_pseudo_classes(v);
    }
}

fn has_pseudo_class(node: &Node) -> bool {
    if matches!(node, Node::PseudoClassSelector { .. }) {
        return true;
    }
    node.children()
        .is_some_and(|c| c.iter().any(has_pseudo_class))
}

/// Walk a selector-list prelude for Selector nodes (css-tree walk order).
fn collect_selectors<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    if let Node::Selector(_) = node {
        out.push(node);
    }
    if let Some(c) = node.children() {
        for n in c {
            collect_selectors(n, out);
        }
    }
}

fn parse_rule(prelude: &Node, block: &Node, dynamic: bool, rules: &mut Vec<Rule>) {
    let declarations = Rc::new(declarations_of(block));
    let mut sels = Vec::new();
    collect_selectors(prelude, &mut sels);
    for sel in sels {
        let mut clone = sel.clone();
        let has_pseudo = has_pseudo_class(&clone);
        remove_pseudo_classes(&mut clone);
        let selector = generate(&clone, Flavor::CssTree);
        rules.push(Rule {
            specificity: specificity(sel),
            dynamic: has_pseudo || dynamic,
            parsed: select::parse(&selector).and_then(|s| select::check(&s).map(|_| s)),
            selector,
            declarations: declarations.clone(),
        });
    }
}

fn walk_rules(node: &Node, dynamic: bool, rules: &mut Vec<Rule>, top: bool) {
    match node {
        Node::Rule { prelude, block } => parse_rule(prelude, block, dynamic, rules),
        Node::Atrule {
            name,
            prelude,
            block,
        } if top => {
            if matches!(
                name.as_str(),
                "keyframes" | "-webkit-keyframes" | "-o-keyframes" | "-moz-keyframes"
            ) {
                return;
            }
            if let Some(p) = prelude {
                walk_rules(p, true, rules, false);
            }
            if let Some(b) = block {
                walk_rules(b, true, rules, false);
            }
        }
        _ => {
            if let Some(c) = node.children() {
                for n in c {
                    walk_rules(n, dynamic, rules, top);
                }
            }
            if let Node::Atrule { prelude, block, .. } = node {
                if let Some(p) = prelude {
                    walk_rules(p, dynamic, rules, top);
                }
                if let Some(b) = block {
                    walk_rules(b, dynamic, rules, top);
                }
            }
        }
    }
}

pub fn parse_stylesheet(css: &str, dynamic: bool) -> Vec<Rule> {
    let mut rules = Vec::new();
    let o = Options {
        parse_value: false,
        parse_atrule_prelude: false,
        ..Default::default()
    };
    if let Some(ast) = parser::parse(css, Context::StyleSheet, o) {
        walk_rules(&ast, dynamic, &mut rules, true);
    }
    rules
}

thread_local! {
    static DECL_CACHE: std::cell::RefCell<HashMap<String, Rc<Vec<Decl>>>> = Default::default();
}

/// Clears the per-thread style declaration cache (called per `optimize`).
pub fn clear_caches() {
    DECL_CACHE.with(|c| c.borrow_mut().clear());
}

/// `parseStyleDeclarations`, memoized by style text (a pure function).
pub fn style_declarations(css: &str) -> Rc<Vec<Decl>> {
    if let Some(d) = DECL_CACHE.with(|c| c.borrow().get(css).cloned()) {
        return d;
    }
    let d = Rc::new(parse_style_declarations(css));
    DECL_CACHE.with(|c| c.borrow_mut().insert(css.to_string(), d.clone()));
    d
}

pub fn parse_style_declarations(css: &str) -> Vec<Decl> {
    let o = Options {
        parse_value: false,
        ..Default::default()
    };
    match parser::parse(css, Context::DeclarationList, o) {
        Some(ast) => {
            let mut out = Vec::new();
            fn walk(n: &Node, out: &mut Vec<Decl>) {
                if let Node::Declaration {
                    important,
                    property,
                    value,
                } = n
                {
                    out.push(Decl {
                        name: property.clone(),
                        value: generate(value, Flavor::CssTree),
                        important: *important == Important::Yes,
                    });
                    return;
                }
                if let Some(c) = n.children() {
                    for x in c {
                        walk(x, out);
                    }
                }
                if let Node::Rule { block, .. }
                | Node::Atrule {
                    block: Some(block), ..
                } = n
                {
                    walk(block, out);
                }
            }
            walk(&ast, &mut out);
            out
        }
        None => Vec::new(),
    }
}

pub fn collect_stylesheet(doc: &Doc) -> Stylesheet {
    let mut rules = Vec::new();
    crate::xast::walk_elements(doc, ROOT, &mut |node, _| {
        if doc.is(node, "style") {
            let ty = doc.attr(node, "type");
            if ty.is_none_or(|t| t.is_empty() || t == "text/css") {
                let dynamic = doc.attr(node, "media").is_some_and(|m| m != "all");
                for &c in doc.children(node) {
                    if let Kind::Text(v) | Kind::Cdata(v) = doc.kind(c) {
                        rules.extend(parse_stylesheet(v, dynamic));
                    }
                }
            }
        }
        false
    });
    // stable sort by specificity
    rules.sort_by(|a, b| compare_specificity(&a.specificity, &b.specificity));
    Stylesheet {
        rules,
        parents: parents_snapshot(doc),
    }
}

impl Stylesheet {
    fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.parents.get(id).copied().flatten()
    }
}

fn compute_own_style(doc: &Doc, ss: &Stylesheet, node: NodeId) -> ComputedStyles {
    let mut computed = ComputedStyles::default();
    let mut important: Vec<(String, bool)> = Vec::new();
    let imp_get = |important: &Vec<(String, bool)>, n: &str| {
        important.iter().find(|(k, _)| k == n).map(|(_, v)| *v)
    };
    let imp_set = |important: &mut Vec<(String, bool)>, n: &str, v: bool| {
        if let Some(s) = important.iter_mut().find(|(k, _)| k == n) {
            s.1 = v;
        } else {
            important.push((n.to_string(), v));
        }
    };
    for (name, value) in doc.attrs(node).iter() {
        if is_presentation(name) {
            computed.set(
                name,
                ComputedStyle {
                    value: Computed::Static(value.to_string()),
                    inherited: false,
                },
            );
            imp_set(&mut important, name, false);
        }
    }
    if !ss.rules.is_empty() {
        for rule in &ss.rules {
            let matched = match &rule.parsed {
                _ if rule.selector.is_empty() => false,
                Ok(sel) => select::is(doc, node, sel, Some(&ss.parents)),
                Err(e) => {
                    // css-select throws here in svgo
                    crate::crash(e.clone());
                    false
                }
            };
            if matched {
                for d in rule.declarations.iter() {
                    let cur = computed.get(&d.name);
                    if cur.is_some_and(|c| c.value == Computed::Dynamic) {
                        continue;
                    }
                    if rule.dynamic {
                        computed.set(
                            &d.name,
                            ComputedStyle {
                                value: Computed::Dynamic,
                                inherited: false,
                            },
                        );
                        continue;
                    }
                    if cur.is_none() || d.important || imp_get(&important, &d.name) == Some(false) {
                        computed.set(
                            &d.name,
                            ComputedStyle {
                                value: Computed::Static(d.value.clone()),
                                inherited: false,
                            },
                        );
                        imp_set(&mut important, &d.name, d.important);
                    }
                }
            }
        }
    }
    if let Some(style) = doc.attr(node, "style") {
        for d in style_declarations(style).iter() {
            let cur = computed.get(&d.name);
            if cur.is_some_and(|c| c.value == Computed::Dynamic) {
                continue;
            }
            if cur.is_none() || d.important || imp_get(&important, &d.name) == Some(false) {
                computed.set(
                    &d.name,
                    ComputedStyle {
                        value: Computed::Static(d.value.clone()),
                        inherited: false,
                    },
                );
                imp_set(&mut important, &d.name, d.important);
            }
        }
    }
    computed
}

pub fn compute_style(doc: &Doc, ss: &Stylesheet, node: NodeId) -> ComputedStyles {
    let mut styles = compute_own_style(doc, ss, node);
    let mut parent = ss.parent(node);
    while let Some(p) = parent {
        if p == ROOT {
            break;
        }
        let inherited = compute_own_style(doc, ss, p);
        for (name, c) in inherited.0 {
            if styles.get(&name).is_none()
                && INHERITABLE_ATTRS.contains(&name.as_str())
                && !PRESENTATION_NON_INHERITABLE_GROUP_ATTRS.contains(&name.as_str())
            {
                styles.0.push((
                    name,
                    ComputedStyle {
                        value: c.value,
                        inherited: true,
                    },
                ));
            }
        }
        parent = ss.parent(p);
    }
    styles
}

/// Attribute names used by a selector (css-what parse; ids/classes count as
/// `id`/`class`).
pub fn selector_attribute_names(selector: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(sel) = select::parse(selector) {
        for compound in &sel {
            for t in compound {
                if let select::Tok::Attribute { name, .. } = t {
                    out.push(name.clone());
                }
            }
        }
    }
    out
}

/// svgo `includesAttrSelector` on a selector string.
pub fn includes_attr_selector(
    selector: &str,
    name: &str,
    value: Option<&str>,
    traversed: bool,
) -> bool {
    let Ok(sel) = select::parse(selector) else {
        return false;
    };
    for sub in &sel {
        let found = sub.iter().enumerate().any(|(i, seg)| {
            if traversed {
                if i == sub.len() - 1 {
                    return false;
                }
                if !sub[i + 1].is_traversal() {
                    return false;
                }
            }
            match seg {
                select::Tok::Attribute {
                    name: n, value: v, ..
                } if n == name => value.is_none_or(|val| v == val),
                _ => false,
            }
        });
        if found {
            return true;
        }
    }
    false
}
