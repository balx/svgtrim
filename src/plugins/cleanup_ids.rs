use super::Params;
use crate::js::encode_uri;
use crate::tools::{find_references, has_scripts};
use crate::xast::{Doc, NodeId, Visitor, visit};
use std::collections::HashMap;

const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn generate_id(cur: &mut Vec<usize>) {
    if cur.is_empty() {
        cur.push(0);
        return;
    }
    let max = CHARS.len() - 1;
    *cur.last_mut().unwrap() += 1;
    for i in (1..cur.len()).rev() {
        if cur[i] > max {
            cur[i] = 0;
            cur[i - 1] += 1;
        }
    }
    if cur[0] > max {
        cur[0] = 0;
        cur.insert(0, 0);
    }
}

struct V {
    force: bool,
    remove: bool,
    minify: bool,
    preserve: Vec<String>,
    prefixes: Vec<String>,
    node_by_id: Vec<(String, NodeId)>,
    node_index: HashMap<String, usize>,
    refs: Vec<(String, Vec<(NodeId, String)>)>,
    refs_index: HashMap<String, usize>,
    deopt: bool,
}

impl V {
    fn preserved(&self, id: &str) -> bool {
        self.preserve.iter().any(|p| p == id)
            || self.prefixes.iter().any(|p| id.starts_with(p.as_str()))
    }
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, _p: NodeId) -> bool {
        if !doc.is_element(node) {
            return false;
        }
        if !self.force {
            if (doc.is(node, "style") && doc.child_count(node) != 0) || has_scripts(doc, node) {
                self.deopt = true;
                return false;
            }
            if doc.is(node, "svg") && doc.children(node).iter().all(|&c| doc.is(c, "defs")) {
                return true;
            }
        }
        for (name, value) in doc.attrs(node).0.clone() {
            if name == "id" {
                if self.node_index.contains_key(&value) {
                    doc.remove_attr(node, "id");
                } else {
                    self.node_index.insert(value.clone(), self.node_by_id.len());
                    self.node_by_id.push((value, node));
                }
            } else {
                let ids = match find_references(&name, &value) {
                    Ok(ids) => ids,
                    Err(e) => {
                        doc.error = Some(e);
                        return true;
                    }
                };
                for id in ids {
                    let i = match self.refs_index.get(&id) {
                        Some(&i) => i,
                        None => {
                            self.refs.push((id.clone(), Vec::new()));
                            self.refs_index.insert(id, self.refs.len() - 1);
                            self.refs.len() - 1
                        }
                    };
                    self.refs[i].1.push((node, name.clone()));
                }
            }
        }
        false
    }

    fn root_exit(&mut self, doc: &mut Doc) {
        if self.deopt {
            return;
        }
        let mut current: Vec<usize> = Vec::new();
        let mut live: Vec<bool> = vec![true; self.node_by_id.len()];
        let lookup =
            |s: &Self, live: &[bool], id: &str| s.node_index.get(id).copied().filter(|&i| live[i]);
        for (id, refs) in &self.refs {
            let Some(ni) = lookup(self, &live, id) else {
                continue;
            };
            let node = self.node_by_id[ni].1;
            if self.minify && !self.preserved(id) {
                let mut cur_s;
                loop {
                    generate_id(&mut current);
                    cur_s = current
                        .iter()
                        .map(|&i| CHARS[i] as char)
                        .collect::<String>();
                    if !(self.preserved(&cur_s)
                        || (self.refs_index.contains_key(&cur_s)
                            && lookup(self, &live, &cur_s).is_none()))
                    {
                        break;
                    }
                }
                doc.set_attr(node, "id", cur_s.clone());
                for (el, name) in refs {
                    let Some(value) = doc.attr(*el, name).map(String::from) else {
                        continue;
                    };
                    let nv = if value.contains('#') {
                        value
                            .replacen(&format!("#{}", encode_uri(id)), &format!("#{}", cur_s), 1)
                            .replacen(&format!("#{}", id), &format!("#{}", cur_s), 1)
                    } else {
                        value.replacen(&format!("{}.", id), &format!("{}.", cur_s), 1)
                    };
                    doc.set_attr(*el, name, nv);
                }
            }
            live[ni] = false;
        }
        if self.remove {
            for (i, (id, node)) in self.node_by_id.iter().enumerate() {
                if live[i] && !self.preserved(id) {
                    doc.remove_attr(*node, "id");
                }
            }
        }
    }
}

pub fn cleanup_ids(doc: &mut Doc, p: &Params) {
    let mut v = V {
        force: p.bool("force", false),
        remove: p.bool("remove", true),
        minify: p.bool("minify", true),
        preserve: p.str_list("preserve"),
        prefixes: p.str_list("preservePrefixes"),
        node_by_id: vec![],
        node_index: HashMap::new(),
        refs: vec![],
        refs_index: HashMap::new(),
        deopt: false,
    };
    visit(doc, &mut v);
}
