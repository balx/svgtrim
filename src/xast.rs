//! Document tree mirroring svgo's XAST, including the JS array-identity
//! semantics its visitor relies on (detaching a node replaces the parent's
//! children array while a running loop keeps iterating the old one).

pub type NodeId = usize;
pub const ROOT: NodeId = 0;
const NO_ARRAY: usize = usize::MAX;

#[derive(Clone, Debug, Default)]
pub struct Attrs(pub Vec<(String, String)>);

impl Attrs {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n == name)
    }
    /// JS `obj[name] = value`: keeps position for existing keys.
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        if let Some(slot) = self.0.iter_mut().find(|(n, _)| n == name) {
            slot.1 = value;
        } else {
            self.0.push((name.to_string(), value));
        }
    }
    /// JS `delete obj[name]`.
    pub fn remove(&mut self, name: &str) -> Option<String> {
        let i = self.0.iter().position(|(n, _)| n == name)?;
        Some(self.0.remove(i).1)
    }
    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|(n, _)| n.clone()).collect()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }
}

#[derive(Clone, Debug)]
pub enum Kind {
    Root,
    Element { name: String, attrs: Attrs },
    Text(String),
    Cdata(String),
    Comment(String),
    Doctype(String),
    Instruction { name: String, value: String },
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    children: usize,
    pub parent: Option<NodeId>,
}

#[derive(Clone, Debug)]
pub struct Doc {
    pub nodes: Vec<Node>,
    arrays: Vec<Vec<NodeId>>,
    array_owner: Vec<NodeId>,
    iterating: Vec<u32>,
    /// svgo caches parsed path data on the element (`node.pathJS`).
    pub path_js: std::collections::HashMap<NodeId, Vec<crate::path::PathItem>>,
    /// Set by a plugin when svgo would have thrown (e.g. csso crashing).
    pub error: Option<String>,
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

impl Doc {
    pub fn new() -> Doc {
        let mut d = Doc {
            nodes: Vec::new(),
            arrays: Vec::new(),
            array_owner: Vec::new(),
            iterating: Vec::new(),
            path_js: Default::default(),
            error: None,
        };
        d.alloc(Kind::Root);
        d
    }

    pub fn alloc(&mut self, kind: Kind) -> NodeId {
        let id = self.nodes.len();
        let children = if matches!(kind, Kind::Root | Kind::Element { .. }) {
            self.arrays.push(Vec::new());
            self.array_owner.push(id);
            self.iterating.push(0);
            self.arrays.len() - 1
        } else {
            NO_ARRAY
        };
        self.nodes.push(Node {
            kind,
            children,
            parent: None,
        });
        id
    }

    pub fn new_element(&mut self, name: &str) -> NodeId {
        self.alloc(Kind::Element {
            name: name.to_string(),
            attrs: Attrs::default(),
        })
    }

    /// Appends a child (parser use).
    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        let a = self.nodes[parent].children;
        self.arrays[a].push(child);
        self.nodes[child].parent = Some(parent);
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        let a = self.nodes[id].children;
        if a == NO_ARRAY { &[] } else { &self.arrays[a] }
    }

    pub fn child_count(&self, id: NodeId) -> usize {
        self.children(id).len()
    }

    pub fn kind(&self, id: NodeId) -> &Kind {
        &self.nodes[id].kind
    }

    pub fn is_element(&self, id: NodeId) -> bool {
        matches!(self.nodes[id].kind, Kind::Element { .. })
    }

    pub fn name(&self, id: NodeId) -> &str {
        match &self.nodes[id].kind {
            Kind::Element { name, .. } => name,
            _ => "",
        }
    }

    pub fn is(&self, id: NodeId, n: &str) -> bool {
        matches!(&self.nodes[id].kind, Kind::Element { name, .. } if name == n)
    }

    pub fn set_name(&mut self, id: NodeId, n: &str) {
        if let Kind::Element { name, .. } = &mut self.nodes[id].kind {
            *name = n.to_string();
        }
    }

    pub fn attrs(&self, id: NodeId) -> &Attrs {
        static EMPTY: Attrs = Attrs(Vec::new());
        match &self.nodes[id].kind {
            Kind::Element { attrs, .. } => attrs,
            _ => &EMPTY,
        }
    }

    pub fn attrs_mut(&mut self, id: NodeId) -> &mut Attrs {
        match &mut self.nodes[id].kind {
            Kind::Element { attrs, .. } => attrs,
            _ => panic!("not an element"),
        }
    }

    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.attrs(id).get(name)
    }

    pub fn has_attr(&self, id: NodeId, name: &str) -> bool {
        self.attrs(id).has(name)
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: impl Into<String>) {
        self.attrs_mut(id).set(name, value)
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) -> Option<String> {
        self.attrs_mut(id).remove(name)
    }

    /// Text or CDATA value.
    pub fn text_value(&self, id: NodeId) -> Option<&str> {
        match &self.nodes[id].kind {
            Kind::Text(v) | Kind::Cdata(v) => Some(v),
            _ => None,
        }
    }

    /// `parentNode.children.includes(node)`.
    pub fn is_child_of(&self, node: NodeId, parent: NodeId) -> bool {
        self.nodes[node].parent == Some(parent)
    }

    /// svgo's `detachNodeFromParent`.
    pub fn detach(&mut self, node: NodeId, parent: NodeId) {
        let a = self.nodes[parent].children;
        if a == NO_ARRAY {
            return;
        }
        if self.iterating[a] > 0 {
            let filtered: Vec<NodeId> = self.arrays[a]
                .iter()
                .copied()
                .filter(|&c| c != node)
                .collect();
            self.set_children_array(parent, filtered);
        } else {
            self.arrays[a].retain(|&c| c != node);
        }
        if self.nodes[node].parent == Some(parent) {
            self.nodes[node].parent = None;
        }
    }

    fn set_children_array(&mut self, parent: NodeId, list: Vec<NodeId>) {
        let old = self.nodes[parent].children;
        self.arrays.push(list);
        self.array_owner.push(parent);
        self.iterating.push(0);
        self.nodes[parent].children = self.arrays.len() - 1;
        if self.iterating[old] == 0 {
            self.arrays[old] = Vec::new();
        }
    }

    /// `node.children = list` (a new array).
    pub fn replace_children(&mut self, parent: NodeId, list: Vec<NodeId>) {
        let old = self.nodes[parent].children;
        for i in 0..self.arrays[old].len() {
            let c = self.arrays[old][i];
            if self.nodes[c].parent == Some(parent) && !list.contains(&c) {
                self.nodes[c].parent = None;
            }
        }
        for &c in &list {
            self.nodes[c].parent = Some(parent);
        }
        self.set_children_array(parent, list);
    }

    /// In-place `parent.children.splice(index, remove, ...insert)`.
    pub fn splice(&mut self, parent: NodeId, index: usize, remove: usize, insert: &[NodeId]) {
        let a = self.nodes[parent].children;
        let removed: Vec<NodeId> = self.arrays[a]
            .splice(index..index + remove, insert.iter().copied())
            .collect();
        for c in removed {
            if self.nodes[c].parent == Some(parent) {
                self.nodes[c].parent = None;
            }
        }
        for &c in insert {
            self.nodes[c].parent = Some(parent);
        }
    }

    /// In-place reorder of a node's children (Array.prototype.sort).
    pub fn children_mut(&mut self, id: NodeId) -> &mut Vec<NodeId> {
        let a = self.nodes[id].children;
        &mut self.arrays[a]
    }

    /// Calls `f` for each child of `id` reading the *live* array by index, as
    /// a JS `for...of` over `node.children` does.
    pub fn begin_iter(&mut self, id: NodeId) -> usize {
        let a = self.nodes[id].children;
        self.iterating[a] += 1;
        a
    }
    pub fn iter_get(&self, a: usize, i: usize) -> Option<NodeId> {
        self.arrays[a].get(i).copied()
    }
    pub fn end_iter(&mut self, a: usize) {
        self.iterating[a] -= 1;
        if self.iterating[a] == 0 && self.nodes[self.array_owner[a]].children != a {
            self.arrays[a] = Vec::new();
        }
    }

    /// Element children only.
    pub fn element_children(&self, id: NodeId) -> Vec<NodeId> {
        self.children(id)
            .iter()
            .copied()
            .filter(|&c| self.is_element(c))
            .collect()
    }
}

/// svgo visitor. `enter` returning true means `visitSkip`.
pub trait Visitor {
    fn enter(&mut self, _doc: &mut Doc, _node: NodeId, _parent: NodeId) -> bool {
        false
    }
    fn exit(&mut self, _doc: &mut Doc, _node: NodeId, _parent: NodeId) {}
    fn root_enter(&mut self, _doc: &mut Doc) {}
    fn root_exit(&mut self, _doc: &mut Doc) {}
}

pub fn visit(doc: &mut Doc, v: &mut dyn Visitor) {
    v.root_enter(doc);
    visit_children(doc, ROOT, v);
    v.root_exit(doc);
}

fn visit_children(doc: &mut Doc, id: NodeId, v: &mut dyn Visitor) {
    let a = doc.begin_iter(id);
    let mut i = 0;
    while let Some(child) = doc.iter_get(a, i) {
        visit_node(doc, child, id, v);
        i += 1;
    }
    doc.end_iter(a);
}

fn visit_node(doc: &mut Doc, node: NodeId, parent: NodeId, v: &mut dyn Visitor) {
    if v.enter(doc, node, parent) {
        return;
    }
    if doc.is_element(node) && doc.is_child_of(node, parent) {
        visit_children(doc, node, v);
    }
    v.exit(doc, node, parent);
}

/// Simple pre-order walk over elements with an enter callback (for the many
/// `visit(root, { element: { enter } })` pre-passes in svgo).
pub fn walk_elements(doc: &Doc, id: NodeId, f: &mut dyn FnMut(NodeId, NodeId) -> bool) {
    for &c in doc.children(id) {
        if doc.is_element(c) {
            if f(c, id) {
                continue;
            }
            walk_elements(doc, c, f);
        }
    }
}

/// Snapshot of each node's parent (svgo computes such maps at plugin start).
pub fn parents_snapshot(doc: &Doc) -> Vec<Option<NodeId>> {
    let mut p = vec![None; doc.nodes.len()];
    fn rec(doc: &Doc, id: NodeId, p: &mut Vec<Option<NodeId>>) {
        for &c in doc.children(id) {
            p[c] = Some(id);
            rec(doc, c, p);
        }
    }
    rec(doc, ROOT, &mut p);
    p
}
