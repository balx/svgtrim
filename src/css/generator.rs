//! Port of css-tree's generator ("safe" token spacing).

use super::parser::{Important, Node};
use super::tokenizer::{self as tk, T};
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Flavor {
    /// css-tree 3.2.1 as used directly by svgo
    CssTree,
    /// csso 5 (css-tree 2.2.1 + csso's String/Url generators)
    Csso,
}

#[derive(Clone, Copy)]
enum K {
    T(T),
    C(u8),
}

fn kcode(k: &K) -> u32 {
    match k {
        K::T(t) => (*t as u32) << 1,
        K::C(c) => (*c as u32).min(0x80) << 7,
    }
}

fn safe_pairs() -> &'static HashSet<u32> {
    static S: OnceLock<HashSet<u32>> = OnceLock::new();
    S.get_or_init(|| {
        use K::C;
        use T::*;
        let t = K::T;
        let mut pairs: Vec<(K, K)> = Vec::new();
        // css-tree token-before.js specPairs: these six "firsts" share one list
        for f in [
            t(Ident),
            t(AtKeyword),
            t(Hash),
            t(Dimension),
            C(b'#'),
            C(b'-'),
        ] {
            for n in [
                t(Ident),
                t(Function),
                t(Url),
                t(BadUrl),
                C(b'-'),
                t(Number),
                t(Percentage),
                t(Dimension),
                t(Cdc),
            ] {
                let f2 = f;
                pairs.push((f2, n));
            }
        }
        pairs.extend([
            (t(Ident), t(LeftParen)),
            (t(Number), t(Ident)),
            (t(Number), t(Function)),
            (t(Number), t(Url)),
            (t(Number), t(BadUrl)),
            (t(Number), t(Number)),
            (t(Number), t(Percentage)),
            (t(Number), t(Dimension)),
            (t(Number), C(b'%')),
            (t(Number), t(Cdc)),
            (C(b'@'), t(Ident)),
            (C(b'@'), t(Function)),
            (C(b'@'), t(Url)),
            (C(b'@'), t(BadUrl)),
            (C(b'@'), C(b'-')),
            (C(b'@'), t(Cdc)),
            (C(b'.'), t(Number)),
            (C(b'.'), t(Percentage)),
            (C(b'.'), t(Dimension)),
            (C(b'+'), t(Number)),
            (C(b'+'), t(Percentage)),
            (C(b'+'), t(Dimension)),
            (C(b'/'), C(b'*')),
            // safePairs additions
            (t(Ident), t(Hash)),
            (t(Dimension), t(Hash)),
            (t(Hash), t(Hash)),
            (t(AtKeyword), t(LeftParen)),
            (t(AtKeyword), t(String)),
            (t(AtKeyword), t(Colon)),
            (t(Percentage), t(Percentage)),
            (t(Percentage), t(Dimension)),
            (t(Percentage), t(Function)),
            (t(Percentage), C(b'-')),
            (t(RightParen), t(Ident)),
            (t(RightParen), t(Function)),
            (t(RightParen), t(Percentage)),
            (t(RightParen), t(Dimension)),
            (t(RightParen), t(Hash)),
            (t(RightParen), C(b'-')),
        ]);
        pairs
            .into_iter()
            .map(|(a, b)| kcode(&a) << 16 | kcode(&b))
            .collect()
    })
}

pub struct Gen {
    pub out: String,
    prev: u32,
    flavor: Flavor,
}

impl Gen {
    pub fn new(flavor: Flavor) -> Gen {
        Gen {
            out: String::new(),
            prev: 0,
            flavor,
        }
    }

    fn token_before(&self, ty: T, value: &str) -> u32 {
        let first = value.chars().next().map_or(0u32, |c| c as u32);
        let next_code = if ty == T::Delim {
            first.min(0x80) << 7
        } else {
            (ty as u32) << 1
        };
        let pairs = safe_pairs();
        let key_prev = (self.prev & 0xfffe) << 16;
        let emit = if (first == b'-' as u32 && ty != T::Ident && ty != T::Function && ty != T::Cdc)
            || first == b'+' as u32
        {
            pairs.contains(&(key_prev | first << 7))
        } else {
            pairs.contains(&(key_prev | next_code))
        };
        next_code | emit as u32
    }

    pub fn token(&mut self, ty: T, value: &str) {
        self.token_s(ty, value, false);
    }

    fn token_s(&mut self, ty: T, value: &str, suppress: bool) {
        self.prev = self.token_before(ty, value);
        if (!suppress || self.flavor == Flavor::Csso) && self.prev & 1 == 1 {
            self.out.push(' ');
        }
        self.out.push_str(value);
        if ty == T::Delim && value.starts_with('\\') {
            self.out.push('\n');
        }
    }

    pub fn tokenize(&mut self, raw: &str) {
        for (ty, start, end) in tk::tokenize(raw) {
            self.token_s(ty, &raw[start..end], start != 0);
        }
    }

    fn children(&mut self, list: &[Node]) {
        for n in list {
            self.node(n);
        }
    }

    pub fn node(&mut self, node: &Node) {
        use Node::*;
        match node {
            StyleSheet(c) | AtrulePrelude(c) | Value(c) | Selector(c) | MediaQuery(c) => {
                self.children(c)
            }
            Comment(v) => self.token(T::Comment, &format!("/*{}*/", v)),
            Cdo => self.token(T::Cdo, "<!--"),
            Cdc => self.token(T::Cdc, "-->"),
            Rule { prelude, block } => {
                self.node(prelude);
                self.node(block);
            }
            Atrule {
                name,
                prelude,
                block,
            } => {
                self.token(T::AtKeyword, &format!("@{}", name));
                if let Some(p) = prelude {
                    self.node(p);
                }
                match block {
                    Some(b) => self.node(b),
                    None => self.token(T::Semicolon, ";"),
                }
            }
            Block(c) => {
                self.token(T::LeftCurly, "{");
                self.decl_children(c);
                self.token(T::RightCurly, "}");
            }
            DeclarationList(c) => self.decl_children(c),
            Declaration {
                important,
                property,
                value,
            } => {
                self.token(T::Ident, property);
                self.token(T::Colon, ":");
                self.node(value);
                match important {
                    Important::No => {}
                    Important::Yes => {
                        self.token(T::Delim, "!");
                        self.token(T::Ident, "important");
                    }
                    Important::Other(s) => {
                        self.token(T::Delim, "!");
                        self.token(T::Ident, s);
                    }
                }
            }
            Raw(v) => self.tokenize(v),
            SelectorList(c) | MediaQueryList(c) => {
                for (i, n) in c.iter().enumerate() {
                    if i > 0 {
                        self.token(T::Comma, ",");
                    }
                    self.node(n);
                }
            }
            TypeSelector(n) => self.tokenize(n),
            IdSelector(n) => self.token(T::Delim, &format!("#{}", n)),
            ClassSelector(n) => {
                self.token(T::Delim, ".");
                self.token(T::Ident, n);
            }
            AttributeSelector {
                name,
                matcher,
                value,
                flags,
            } => {
                self.token(T::Delim, "[");
                self.token(T::Ident, name);
                if let Some(m) = matcher {
                    self.tokenize(m);
                    if let Some(v) = value {
                        self.node(v);
                    }
                }
                if let Some(f) = flags {
                    self.token(T::Ident, f);
                }
                self.token(T::Delim, "]");
            }
            PseudoClassSelector { name, children } | PseudoElementSelector { name, children } => {
                self.token(T::Colon, ":");
                if matches!(node, PseudoElementSelector { .. }) {
                    self.token(T::Colon, ":");
                }
                match children {
                    None => self.token(T::Ident, name),
                    Some(c) => {
                        self.token(T::Function, &format!("{}(", name));
                        self.children(c);
                        self.token(T::RightParen, ")");
                    }
                }
            }
            Combinator(n) => self.tokenize(n),
            NestingSelector => self.token(T::Delim, "&"),
            Identifier(n) => self.token(T::Ident, n),
            Number(v) => self.token(T::Number, v),
            Dimension { value, unit } => self.token(T::Dimension, &format!("{}{}", value, unit)),
            Percentage(v) => self.token(T::Percentage, &format!("{}%", v)),
            Hash(v) => self.token(T::Hash, &format!("#{}", v)),
            Str(v) => {
                let s = match self.flavor {
                    Flavor::CssTree => tk::encode_string(v, false),
                    Flavor::Csso => csso_string(v),
                };
                self.token(T::String, &s);
            }
            Url(v) => {
                let s = match self.flavor {
                    Flavor::CssTree => tk::encode_url(v),
                    Flavor::Csso => {
                        let enc = tk::encode_url(v);
                        let st = csso_string(v);
                        if enc.chars().count() <= st.chars().count() + 5 {
                            enc
                        } else {
                            format!("url({})", st)
                        }
                    }
                };
                self.token(T::Url, &s);
            }
            Function { name, children } => {
                self.token(T::Function, &format!("{}(", name));
                self.children(children);
                self.token(T::RightParen, ")");
            }
            Operator(v) => self.tokenize(v),
            Parentheses(c) => {
                self.token(T::LeftParen, "(");
                self.children(c);
                self.token(T::RightParen, ")");
            }
            Brackets(c) => {
                self.token(T::Delim, "[");
                self.children(c);
                self.token(T::Delim, "]");
            }
            UnicodeRange(v) => self.token(T::Ident, v),
            WhiteSpace(v) => self.token(T::WhiteSpace, v),
            MediaFeature { name, value } => {
                self.token(T::LeftParen, "(");
                self.token(T::Ident, name);
                if let Some(v) = value {
                    self.token(T::Colon, ":");
                    self.node(v);
                }
                self.token(T::RightParen, ")");
            }
            Ratio { left, right } => {
                self.node(left);
                self.token(T::Delim, "/");
                match right {
                    Some(r) => self.node(r),
                    None => self.token(T::Number, "1"),
                }
            }
        }
    }

    fn decl_children(&mut self, c: &[Node]) {
        for (i, n) in c.iter().enumerate() {
            if i > 0 && matches!(c[i - 1], Node::Declaration { .. }) {
                self.token(T::Semicolon, ";");
            }
            self.node(n);
        }
    }
}

fn csso_string(v: &str) -> String {
    let a = tk::encode_string(v, true);
    let q = tk::encode_string(v, false);
    if a.encode_utf16().count() < q.encode_utf16().count() {
        a
    } else {
        q
    }
}

pub fn generate(node: &Node, flavor: Flavor) -> String {
    let mut g = Gen::new(flavor);
    g.node(node);
    g.out
}
