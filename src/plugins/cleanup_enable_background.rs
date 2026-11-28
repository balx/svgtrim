use super::Params;
use super::basic::visit_elements;
use crate::css::generator::{Flavor, generate};
use crate::css::parser::{Context, Node, Options, parse};
use crate::js;
use crate::xast::{Doc, ROOT, walk_elements};

/// `^new\s0\s0\s(num)\s(num)$` with num = `[-+]?\d*\.?\d+([eE][-+]?\d+)?`
fn match_eb(v: &str) -> Option<(&str, &str)> {
    let rest = v.strip_prefix("new")?;
    let mut it = rest;
    for expect in ["0", "0"] {
        let c = it.chars().next()?;
        if !js::is_space(c) {
            return None;
        }
        it = it[c.len_utf8()..].strip_prefix(expect)?;
    }
    let ws = |s: &str| -> Option<usize> {
        s.chars()
            .next()
            .filter(|c| js::is_space(*c))
            .map(|c| c.len_utf8())
    };
    it = &it[ws(it)?..];
    let n1 = num_len(it)?;
    let (a, rest) = it.split_at(n1);
    let rest = &rest[ws(rest)?..];
    let n2 = num_len(rest)?;
    if n2 != rest.len() {
        return None;
    }
    Some((a, rest))
}

fn num_len(s: &str) -> Option<usize> {
    let (num, unit) = super::cleanup_numeric_values::match_numeric_prefix(s)?;
    let _ = unit;
    Some(num.len())
}

fn cleanup_value(value: &str, node_name: &str, w: &str, h: &str) -> Option<String> {
    if let Some((a, b)) = match_eb(value)
        && a == w
        && b == h
    {
        return if node_name == "svg" {
            None
        } else {
            Some("new".into())
        };
    }
    Some(value.to_string())
}

pub fn cleanup_enable_background(doc: &mut Doc, _: &Params) {
    let mut has_filter = false;
    walk_elements(doc, ROOT, &mut |n, _| {
        if doc.is(n, "filter") {
            has_filter = true;
        }
        false
    });
    visit_elements(doc, |doc, node, _| {
        let mut new_style: Option<Vec<Node>> = None;
        let mut eb_index: Option<usize> = None;
        if let Some(style) = doc.attr(node, "style")
            && let Some(Node::DeclarationList(mut children)) =
                parse(style, Context::DeclarationList, Options::default())
        {
            let idx: Vec<usize> = children
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| matches!(c, Node::Declaration { property, .. } if property == "enable-background"))
                    .map(|(i, _)| i)
                    .collect();
            if let Some(&last) = idx.last() {
                for &i in idx[..idx.len() - 1].iter().rev() {
                    children.remove(i);
                }
                eb_index = Some(last - (idx.len() - 1));
            }
            new_style = Some(children);
        }
        let write_style = |doc: &mut Doc, children: Vec<Node>| {
            if children.is_empty() {
                doc.remove_attr(node, "style");
            } else {
                doc.set_attr(
                    node,
                    "style",
                    generate(&Node::DeclarationList(children), Flavor::CssTree),
                );
            }
        };
        if !has_filter {
            doc.remove_attr(node, "enable-background");
            if let Some(mut children) = new_style {
                if let Some(i) = eb_index {
                    children.remove(i);
                }
                write_style(doc, children);
            }
            return false;
        }
        let has_dims = doc.has_attr(node, "width") && doc.has_attr(node, "height");
        let name = doc.name(node).to_string();
        if (name == "svg" || name == "mask" || name == "pattern") && has_dims {
            let w = doc.attr(node, "width").unwrap().to_string();
            let h = doc.attr(node, "height").unwrap().to_string();
            let attr = doc.attr(node, "enable-background").map(String::from);
            match attr.and_then(|v| cleanup_value(&v, &name, &w, &h)) {
                Some(v) => doc.set_attr(node, "enable-background", v),
                None => {
                    doc.remove_attr(node, "enable-background");
                }
            }
            if let (Some(children), Some(i)) = (new_style.as_mut(), eb_index) {
                let Node::Declaration { value, .. } = &mut children[i] else {
                    unreachable!()
                };
                let sv = generate(value, Flavor::CssTree);
                match cleanup_value(&sv, &name, &w, &h) {
                    Some(c) => **value = Node::Raw(c),
                    None => {
                        children.remove(i);
                    }
                }
            }
        }
        if let Some(children) = new_style {
            write_style(doc, children);
        }
        false
    });
}
