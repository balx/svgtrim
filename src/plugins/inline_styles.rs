//! Port of svgo's plugins/inlineStyles.js.

use super::Params;
use crate::collections::PSEUDO_CLASSES;
use crate::css::generator::{Flavor, generate};
use crate::css::parser::{Context, Important, Node, Options, parse};
use crate::css::select;
use crate::style::{includes_attr_selector, is_presentation, specificity};
use crate::xast::{Doc, Kind, NodeId, ROOT, Visitor, visit};

struct StyleEl {
    node: NodeId,
    parent: NodeId,
    ast: Node,
}

struct Sel {
    style: usize,
    /// path of child indices from the stylesheet to the Rule
    rule_path: Vec<usize>,
    /// index of the selector in the rule's SelectorList at collection time
    node: Node,
    text: String,
    removed: bool,
    matched: Option<Vec<NodeId>>,
}

struct V {
    styles: Vec<StyleEl>,
    sels: Vec<Sel>,
    use_mqs: Vec<String>,
    use_pseudos: Vec<String>,
}

fn preserved(name: &str) -> bool {
    PSEUDO_CLASSES
        .iter()
        .any(|(g, v)| (*g == "functional" || *g == "treeStructural") && v.contains(&name))
}

fn css_gen(n: &Node) -> String {
    generate(n, Flavor::CssTree)
}

fn rule_at<'a>(ast: &'a mut Node, path: &[usize]) -> &'a mut Node {
    let mut n = ast;
    for &i in path {
        n = match n {
            Node::Atrule { block: Some(b), .. } => &mut b.children_mut().unwrap()[i],
            Node::Rule { block, .. } => &mut block.children_mut().unwrap()[i],
            other => &mut other.children_mut().unwrap()[i],
        };
    }
    n
}

impl V {
    fn collect(
        &mut self,
        style: usize,
        node: &mut Node,
        path: &mut Vec<usize>,
        atrule: Option<String>,
    ) {
        let list = match node {
            Node::StyleSheet(c) => c,
            Node::Atrule { block: Some(b), .. } => match b.children_mut() {
                Some(c) => c,
                None => return,
            },
            Node::Rule { block, .. } => match block.children_mut() {
                Some(c) => c,
                None => return,
            },
            _ => return,
        };
        for (i, child) in list.iter_mut().enumerate() {
            path.push(i);
            match child {
                Node::Rule { prelude, .. } => {
                    let mq = atrule.clone().unwrap_or_default();
                    if self.use_mqs.contains(&mq)
                        && let Node::SelectorList(sels) = &mut **prelude
                    {
                        for s in sels.iter_mut() {
                            let Node::Selector(children) = s else {
                                continue;
                            };
                            let pseudo_idx: Vec<usize> = children
                                .iter()
                                .enumerate()
                                .filter(|(_, c)| match c {
                                    Node::PseudoClassSelector { name, .. }
                                    | Node::PseudoElementSelector { name, .. } => !preserved(name),
                                    _ => false,
                                })
                                .map(|(k, _)| k)
                                .collect();
                            let pseudo_text = css_gen(&Node::Selector(
                                pseudo_idx.iter().map(|&k| children[k].clone()).collect(),
                            ));
                            if self.use_pseudos.contains(&pseudo_text) {
                                for &k in pseudo_idx.iter().rev() {
                                    children.remove(k);
                                }
                            }
                            let text = css_gen(s);
                            self.sels.push(Sel {
                                style,
                                rule_path: path.clone(),
                                node: s.clone(),
                                text,
                                removed: false,
                                matched: None,
                            });
                        }
                    }
                    // nested rules
                    self.collect(style, child, path, atrule.clone());
                }
                Node::Atrule { name, prelude, .. } => {
                    let mut mq = name.clone();
                    if let Some(p) = prelude {
                        mq.push(' ');
                        mq.push_str(&css_gen(p));
                    }
                    self.collect(style, child, path, Some(mq));
                }
                _ => {}
            }
            path.pop();
        }
    }
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, parent: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if doc.is(node, "foreignObject") {
            return true;
        }
        if !doc.is(node, "style") || doc.child_count(node) == 0 {
            return false;
        }
        if doc
            .attr(node, "type")
            .is_some_and(|t| !t.is_empty() && t != "text/css")
        {
            return false;
        }
        let css: String = doc
            .children(node)
            .iter()
            .filter_map(|&c| doc.text_value(c))
            .collect();
        let o = Options {
            parse_value: false,
            parse_custom_property: false,
            ..Default::default()
        };
        let Some(mut ast) = parse(&css, Context::StyleSheet, o) else {
            return false;
        };
        let idx = self.styles.len();
        self.collect(idx, &mut ast, &mut Vec::new(), None);
        self.styles.push(StyleEl { node, parent, ast });
        false
    }
}

pub fn inline_styles(doc: &mut Doc, p: &Params) {
    let only_once = p.bool("onlyMatchedOnce", true);
    let remove_matched = p.bool("removeMatchedSelectors", true);
    let use_mqs = match p.get("useMqs") {
        Some(_) => p.str_list("useMqs"),
        None => vec!["".into(), "screen".into()],
    };
    let use_pseudos = match p.get("usePseudos") {
        Some(_) => p.str_list("usePseudos"),
        None => vec!["".into()],
    };
    let mut v = V {
        styles: vec![],
        sels: vec![],
        use_mqs,
        use_pseudos,
    };
    visit(doc, &mut v);
    if v.styles.is_empty() {
        return;
    }
    let V {
        mut styles,
        mut sels,
        ..
    } = v;
    // sort by specificity ascending (stable), then reverse
    let mut order: Vec<usize> = (0..sels.len()).collect();
    let specs: Vec<[u32; 3]> = sels.iter().map(|s| specificity(&s.node)).collect();
    order.sort_by(|&a, &b| specs[a].cmp(&specs[b]));
    order.reverse();
    let all_texts: Vec<String> = sels.iter().map(|s| s.text.clone()).collect();
    let any_includes = |name: &str, value: Option<&str>, traversed: bool| {
        all_texts
            .iter()
            .any(|t| includes_attr_selector(t, name, value, traversed))
    };

    for &si in &order {
        let text = sels[si].text.clone();
        let parsed = match select::parse(&text).and_then(|s| select::check(&s).map(|_| s)) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let matched = select::select_all(doc, ROOT, &parsed);
        if matched.is_empty() {
            continue;
        }
        if only_once && matched.len() > 1 {
            continue;
        }
        // rule declarations
        let rule = rule_at(&mut styles[sels[si].style].ast, &sels[si].rule_path).clone();
        let mut rule_decls: Vec<Node> = Vec::new();
        collect_decls(&rule, &mut rule_decls);
        for &el in &matched {
            let style = doc.attr(el, "style").unwrap_or("").to_string();
            let o = Options {
                parse_value: false,
                ..Default::default()
            };
            let Some(Node::DeclarationList(list)) = parse(&style, Context::DeclarationList, o)
            else {
                continue;
            };
            // items with stable identities
            let mut items: Vec<(usize, Node)> = list.into_iter().enumerate().collect();
            let mut next_id = items.len();
            let mut by_prop: Vec<(String, usize)> = Vec::new();
            let mut first: Option<usize> = None;
            let mut all_decls: Vec<(usize, String)> = Vec::new();
            for (id, n) in &items {
                collect_decl_props(n, *id, &mut all_decls);
            }
            for (id, prop) in all_decls {
                if first.is_none() {
                    first = Some(id);
                }
                let lp = prop.to_lowercase();
                match by_prop.iter_mut().find(|(k, _)| *k == lp) {
                    Some(e) => e.1 = id,
                    None => by_prop.push((lp, id)),
                }
            }
            for rd in &rule_decls {
                let Node::Declaration {
                    property,
                    important,
                    ..
                } = rd
                else {
                    continue;
                };
                if is_presentation(property) && !any_includes(property, None, false) {
                    doc.remove_attr(el, property);
                }
                let matched_item = by_prop
                    .iter()
                    .find(|(k, _)| k == property)
                    .map(|(_, id)| *id);
                let new_id = next_id;
                next_id += 1;
                match matched_item {
                    None => {
                        let pos = first.and_then(|f| items.iter().position(|(id, _)| *id == f));
                        match pos {
                            Some(pos) => items.insert(pos, (new_id, rd.clone())),
                            None => items.push((new_id, rd.clone())),
                        }
                    }
                    Some(mid) => {
                        let pos = items.iter().position(|(id, _)| *id == mid).unwrap();
                        let cur_imp = matches!(
                            &items[pos].1,
                            Node::Declaration {
                                important: Important::Yes,
                                ..
                            }
                        );
                        if !cur_imp && *important == Important::Yes {
                            items[pos] = (new_id, rd.clone());
                            if let Some(e) = by_prop.iter_mut().find(|(k, _)| k == property) {
                                e.1 = new_id;
                            }
                        }
                    }
                }
            }
            let new_styles = css_gen(&Node::DeclarationList(
                items.into_iter().map(|(_, n)| n).collect(),
            ));
            if !new_styles.is_empty() {
                doc.set_attr(el, "style", new_styles);
            }
        }
        if remove_matched {
            sels[si].removed = true;
        }
        sels[si].matched = Some(matched);
    }

    if !remove_matched {
        return;
    }

    for &si in &order {
        let Some(matched) = sels[si].matched.clone() else {
            continue;
        };
        if only_once && matched.len() > 1 {
            continue;
        }
        let Node::Selector(children) = &sels[si].node else {
            continue;
        };
        for &el in &matched {
            let mut class_list: Vec<String> = Vec::new();
            if let Some(c) = doc.attr(el, "class") {
                for part in c.split(' ') {
                    if !class_list.iter().any(|x| x == part) {
                        class_list.push(part.to_string());
                    }
                }
            }
            for child in children {
                if let Node::ClassSelector(name) = child
                    && !any_includes("class", Some(name), true)
                {
                    class_list.retain(|x| x != name);
                }
            }
            if class_list.is_empty() {
                doc.remove_attr(el, "class");
            } else {
                doc.set_attr(el, "class", class_list.join(" "));
            }
            if let Some(Node::IdSelector(name)) = children.first()
                && doc.attr(el, "id") == Some(name.as_str())
                && !any_includes("id", Some(name), true)
            {
                doc.remove_attr(el, "id");
            }
        }
    }

    // apply selector removals, then drop rules with no selectors left
    let mut removals: Vec<(usize, Vec<usize>, String)> = sels
        .iter()
        .filter(|s| s.removed)
        .map(|s| (s.style, s.rule_path.clone(), s.text.clone()))
        .collect();
    removals.reverse();
    for (style, path, text) in removals {
        let rule = rule_at(&mut styles[style].ast, &path);
        if let Node::Rule { prelude, .. } = rule
            && let Node::SelectorList(list) = &mut **prelude
            && let Some(pos) = list.iter().position(|s| css_gen(s) == text)
        {
            list.remove(pos);
        }
    }
    for style in styles.iter_mut() {
        remove_empty_rules(&mut style.ast);
        let empty = matches!(&style.ast, Node::StyleSheet(c) if c.is_empty());
        if empty {
            doc.detach(style.node, style.parent);
        } else if let Some(&first) = doc.children(style.node).first() {
            let text = css_gen(&style.ast);
            match &mut doc.nodes[first].kind {
                Kind::Text(v) | Kind::Cdata(v) => *v = text,
                _ => {}
            }
        }
    }
}

fn collect_decls(n: &Node, out: &mut Vec<Node>) {
    match n {
        Node::Declaration { .. } => out.push(n.clone()),
        Node::Rule { block, .. } => collect_decls(block, out),
        Node::Atrule { block: Some(b), .. } => collect_decls(b, out),
        _ => {
            if let Some(c) = n.children() {
                for x in c {
                    collect_decls(x, out);
                }
            }
        }
    }
}

fn collect_decl_props(n: &Node, id: usize, out: &mut Vec<(usize, String)>) {
    if let Node::Declaration { property, .. } = n {
        out.push((id, property.clone()));
    }
}

fn remove_empty_rules(n: &mut Node) {
    let list = match n {
        Node::StyleSheet(c) => c,
        Node::Atrule { block: Some(b), .. } => match b.children_mut() {
            Some(c) => c,
            None => return,
        },
        Node::Rule { block, .. } => match block.children_mut() {
            Some(c) => c,
            None => return,
        },
        _ => return,
    };
    list.retain(|c| !matches!(c, Node::Rule { prelude, .. } if matches!(&**prelude, Node::SelectorList(s) if s.is_empty())));
    for c in list.iter_mut() {
        remove_empty_rules(c);
    }
}
