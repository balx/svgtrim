//! Port of css-tree's parser (3.2.1, with a `legacy` switch for the 2.2.1
//! behaviors csso relies on).

use super::tokenizer::{self as tk, T};

#[derive(Clone, Debug, PartialEq)]
pub enum Important {
    No,
    Yes,
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    StyleSheet(Vec<Node>),
    Rule {
        prelude: Box<Node>,
        block: Box<Node>,
    },
    Atrule {
        name: String,
        prelude: Option<Box<Node>>,
        block: Option<Box<Node>>,
    },
    AtrulePrelude(Vec<Node>),
    Block(Vec<Node>),
    Declaration {
        important: Important,
        property: String,
        value: Box<Node>,
    },
    DeclarationList(Vec<Node>),
    Raw(String),
    Value(Vec<Node>),
    SelectorList(Vec<Node>),
    Selector(Vec<Node>),
    TypeSelector(String),
    IdSelector(String),
    ClassSelector(String),
    AttributeSelector {
        name: String,
        matcher: Option<String>,
        value: Option<Box<Node>>,
        flags: Option<String>,
    },
    PseudoClassSelector {
        name: String,
        children: Option<Vec<Node>>,
    },
    PseudoElementSelector {
        name: String,
        children: Option<Vec<Node>>,
    },
    Combinator(String),
    NestingSelector,
    Identifier(String),
    Number(String),
    Dimension {
        value: String,
        unit: String,
    },
    Percentage(String),
    Hash(String),
    Str(String),
    Url(String),
    Function {
        name: String,
        children: Vec<Node>,
    },
    Operator(String),
    Parentheses(Vec<Node>),
    Brackets(Vec<Node>),
    UnicodeRange(String),
    Comment(String),
    WhiteSpace(String),
    Cdo,
    Cdc,
    MediaQueryList(Vec<Node>),
    MediaQuery(Vec<Node>),
    MediaFeature {
        name: String,
        value: Option<Box<Node>>,
    },
    Ratio {
        left: Box<Node>,
        right: Option<Box<Node>>,
    },
}

impl Node {
    pub fn children(&self) -> Option<&Vec<Node>> {
        use Node::*;
        match self {
            StyleSheet(c)
            | AtrulePrelude(c)
            | Block(c)
            | DeclarationList(c)
            | Value(c)
            | SelectorList(c)
            | Selector(c)
            | Function { children: c, .. }
            | Parentheses(c)
            | Brackets(c)
            | MediaQueryList(c)
            | MediaQuery(c) => Some(c),
            PseudoClassSelector {
                children: Some(c), ..
            }
            | PseudoElementSelector {
                children: Some(c), ..
            } => Some(c),
            _ => None,
        }
    }
    pub fn children_mut(&mut self) -> Option<&mut Vec<Node>> {
        use Node::*;
        match self {
            StyleSheet(c)
            | AtrulePrelude(c)
            | Block(c)
            | DeclarationList(c)
            | Value(c)
            | SelectorList(c)
            | Selector(c)
            | Function { children: c, .. }
            | Parentheses(c)
            | Brackets(c)
            | MediaQueryList(c)
            | MediaQuery(c) => Some(c),
            PseudoClassSelector {
                children: Some(c), ..
            }
            | PseudoElementSelector {
                children: Some(c), ..
            } => Some(c),
            _ => None,
        }
    }
    pub fn type_name(&self) -> &'static str {
        use Node::*;
        match self {
            StyleSheet(_) => "StyleSheet",
            Rule { .. } => "Rule",
            Atrule { .. } => "Atrule",
            AtrulePrelude(_) => "AtrulePrelude",
            Block(_) => "Block",
            Declaration { .. } => "Declaration",
            DeclarationList(_) => "DeclarationList",
            Raw(_) => "Raw",
            Value(_) => "Value",
            SelectorList(_) => "SelectorList",
            Selector(_) => "Selector",
            TypeSelector(_) => "TypeSelector",
            IdSelector(_) => "IdSelector",
            ClassSelector(_) => "ClassSelector",
            AttributeSelector { .. } => "AttributeSelector",
            PseudoClassSelector { .. } => "PseudoClassSelector",
            PseudoElementSelector { .. } => "PseudoElementSelector",
            Combinator(_) => "Combinator",
            NestingSelector => "NestingSelector",
            Identifier(_) => "Identifier",
            Number(_) => "Number",
            Dimension { .. } => "Dimension",
            Percentage(_) => "Percentage",
            Hash(_) => "Hash",
            Str(_) => "String",
            Url(_) => "Url",
            Function { .. } => "Function",
            Operator(_) => "Operator",
            Parentheses(_) => "Parentheses",
            Brackets(_) => "Brackets",
            UnicodeRange(_) => "UnicodeRange",
            Comment(_) => "Comment",
            WhiteSpace(_) => "WhiteSpace",
            Cdo => "CDO",
            Cdc => "CDC",
            MediaQueryList(_) => "MediaQueryList",
            MediaQuery(_) => "MediaQuery",
            MediaFeature { .. } => "MediaFeature",
            Ratio { .. } => "Ratio",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub parse_value: bool,
    pub parse_atrule_prelude: bool,
    pub parse_rule_prelude: bool,
    pub parse_custom_property: bool,
    /// css-tree 2.2.1 (as bundled by csso)
    pub legacy: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            parse_value: true,
            parse_atrule_prelude: true,
            parse_rule_prelude: true,
            parse_custom_property: false,
            legacy: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Context {
    StyleSheet,
    DeclarationList,
    Value,
    SelectorList,
}

type R<T> = Result<T, ()>;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Value,
    Selector,
    AtrulePrelude,
}

#[derive(Clone, Copy, PartialEq)]
enum Until {
    BalanceEnd,
    LeftCurly,
    LeftCurlyOrSemicolon,
    ExclamationOrSemicolon,
    SemicolonIncluded,
}

pub struct Parser<'a> {
    src: &'a str,
    s: &'a [u8],
    types: Vec<T>,
    ends: Vec<usize>,
    balance: Vec<usize>,
    count: usize,
    first_char: usize,
    pub idx: usize,
    pub ty: T,
    pub start: usize,
    pub end: usize,
    pub eof: bool,
    o: Options,
}

pub fn parse(src: &str, ctx: Context, o: Options) -> Option<Node> {
    let mut p = Parser::new(src, o);
    let r = match ctx {
        Context::StyleSheet => p.stylesheet(),
        Context::DeclarationList => p.declaration_list(),
        Context::Value => p.value(),
        Context::SelectorList => p.selector_list(),
    };
    match r {
        Ok(n) if p.eof => Some(n),
        _ => None,
    }
}

/// css-tree 2.2.1 `TokenStream.setSource` balance table (as bundled by csso),
/// which differs from 3.x for unbalanced input.
fn legacy_balance(types: &[T], source_len: usize) -> Vec<usize> {
    let count = types.len();
    let mut balance = vec![0usize; count.max(source_len) + 1];
    let mut close: Option<T> = None;
    // (close type, opener index) stack encoded like css-tree; 0 = none
    let mut start: Option<(T, usize)> = None;
    let mut saved: Vec<Option<(T, usize)>> = vec![None; count + 1];
    for (i, &ty) in types.iter().enumerate() {
        if close == Some(ty) {
            let (_, prev) = start.unwrap();
            start = saved[prev];
            close = start.map(|s| s.0);
            balance[i] = prev;
            balance[prev] = i;
            for b in balance.iter_mut().take(i).skip(prev + 1) {
                if *b == source_len {
                    *b = i;
                }
            }
        } else if is_block_opener(ty) {
            saved[i] = start;
            let c = balance_pair(ty).unwrap();
            close = Some(c);
            start = Some((c, i));
            balance[i] = usize::MAX; // overwritten when closed or finalized
        } else {
            balance[i] = source_len;
        }
    }
    balance[count] = source_len;
    balance[source_len] = source_len;
    while let Some((_, prev)) = start {
        start = saved[prev];
        balance[prev] = source_len;
    }
    balance
}

fn is_block_opener(t: T) -> bool {
    matches!(t, T::Function | T::LeftParen | T::LeftSquare | T::LeftCurly)
}

fn balance_pair(t: T) -> Option<T> {
    match t {
        T::Function | T::LeftParen => Some(T::RightParen),
        T::LeftSquare => Some(T::RightSquare),
        T::LeftCurly => Some(T::RightCurly),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str, o: Options) -> Self {
        let toks = tk::tokenize(src);
        let count = toks.len();
        let mut types = Vec::with_capacity(count + 1);
        let mut ends = Vec::with_capacity(count + 1);
        let mut balance = vec![0usize; count + 1];
        let mut balance_start = src.len();
        let mut balance_close: Option<T> = None;
        let mut first_char: Option<usize> = None;
        for (index, &(ty, start, end)) in toks.iter().enumerate() {
            types.push(ty);
            ends.push(end);
            if first_char.is_none() {
                first_char = Some(start);
            }
            balance[index] = balance_start;
            if Some(ty) == balance_close {
                let prev = balance[balance_start];
                balance[balance_start] = index;
                balance_start = prev;
                balance_close = if prev < count + 1 && prev < types.len() {
                    balance_pair(types[prev])
                } else {
                    None
                };
            } else if is_block_opener(ty) {
                balance_start = index;
                balance_close = balance_pair(ty);
            }
        }
        types.push(T::Eof);
        ends.push(src.len());
        if o.legacy {
            balance = legacy_balance(&types[..count], src.len());
        } else {
            balance[count] = count;
        }
        for i in (0..count).filter(|_| !o.legacy) {
            let bs = balance[i];
            if bs <= i {
                let be = balance[bs];
                if be != i {
                    balance[i] = be;
                }
            } else if bs > count {
                balance[i] = count;
            }
        }
        let mut p = Parser {
            src,
            s: src.as_bytes(),
            types,
            ends,
            balance,
            count,
            first_char: first_char.unwrap_or(0),
            idx: 0,
            ty: T::Eof,
            start: 0,
            end: 0,
            eof: false,
            o,
        };
        p.reset();
        p
    }

    fn reset(&mut self) {
        self.eof = false;
        self.idx = usize::MAX; // -1
        self.ty = T::Eof;
        self.start = self.first_char;
        self.end = self.first_char;
        self.next();
    }

    pub fn next(&mut self) {
        let next = self.idx.wrapping_add(1);
        if next < self.count {
            self.idx = next;
            self.start = self.end;
            self.ty = self.types[next];
            self.end = self.ends[next];
        } else {
            self.eof = true;
            self.idx = self.count;
            self.ty = T::Eof;
            self.start = self.src.len();
            self.end = self.src.len();
        }
    }

    fn skip(&mut self, n: isize) {
        let next = self.idx as isize + n;
        if next < self.count as isize && next >= 0 {
            let next = next as usize;
            self.idx = next;
            self.start = if next > 0 {
                self.ends[next - 1]
            } else {
                self.first_char
            };
            self.ty = self.types[next];
            self.end = self.ends[next];
            self.eof = false;
        } else if next < 0 {
            self.reset();
        } else {
            self.idx = self.count;
            self.next();
        }
    }

    fn lookup_type(&self, offset: isize) -> T {
        let i = self.idx as isize + offset;
        if i >= 0 && (i as usize) < self.count {
            self.types[i as usize]
        } else {
            T::Eof
        }
    }

    fn lookup_non_ws_type(&self, mut offset: isize) -> T {
        loop {
            let t = self.lookup_type(offset);
            offset += 1;
            if t != T::WhiteSpace && t != T::Comment {
                return t;
            }
            if t == T::Eof {
                return T::Eof;
            }
        }
    }

    fn lookup_value(&self, offset: isize, reference: &str) -> bool {
        let i = self.idx as isize + offset;
        if i >= 0 && (i as usize) < self.count {
            let i = i as usize;
            let start = if i > 0 {
                self.ends[i - 1]
            } else {
                self.first_char
            };
            tk::cmp_str(self.s, start, self.ends[i], reference)
        } else {
            false
        }
    }

    fn token_start_of(&self, index: usize) -> usize {
        if index == self.idx {
            return self.start;
        }
        if index > 0 {
            if index < self.count {
                self.ends[index - 1]
            } else {
                self.ends[self.count]
            }
        } else {
            self.first_char
        }
    }

    fn char_at(&self, offset: usize) -> u8 {
        tk::at(self.s, offset)
    }

    fn is_delim(&self, c: u8) -> bool {
        self.ty == T::Delim && self.char_at(self.start) == c
    }

    fn is_balance_edge(&self, token_index: usize) -> bool {
        self.balance[self.idx.min(self.count)] < token_index
    }

    fn substr_to_cursor(&self, start: usize) -> String {
        self.src[start..self.start].to_string()
    }

    fn skip_sc(&mut self) {
        while self.ty == T::WhiteSpace || self.ty == T::Comment {
            self.next();
        }
    }

    fn eat(&mut self, t: T) -> R<()> {
        if self.ty != t {
            return Err(());
        }
        self.next();
        Ok(())
    }

    fn consume(&mut self, t: T) -> R<String> {
        let start = self.start;
        self.eat(t)?;
        Ok(self.substr_to_cursor(start))
    }

    fn eat_delim(&mut self, c: u8) -> R<()> {
        if !self.is_delim(c) {
            return Err(());
        }
        self.next();
        Ok(())
    }

    fn consume_function_name(&mut self) -> R<String> {
        let name = self.src[self.start..self.end - 1].to_string();
        self.eat(T::Function)?;
        Ok(name)
    }

    fn until(&self, u: Until, c: u8) -> u8 {
        match u {
            Until::BalanceEnd => 0,
            Until::LeftCurly => (c == b'{') as u8,
            Until::LeftCurlyOrSemicolon => (c == b'{' || c == b';') as u8,
            Until::ExclamationOrSemicolon => (c == b'!' || c == b';') as u8,
            Until::SemicolonIncluded => {
                if c == b';' {
                    2
                } else {
                    0
                }
            }
        }
    }

    fn skip_until_balanced(&mut self, start_token: usize, u: Until) {
        let mut cursor = start_token;
        while cursor < self.count {
            let balance_end = self.balance[cursor];
            if balance_end < start_token {
                break;
            }
            let offset = if cursor > 0 {
                self.ends[cursor - 1]
            } else {
                self.first_char
            };
            match self.until(u, self.char_at(offset)) {
                1 => break,
                2 => {
                    cursor += 1;
                    break;
                }
                _ => {
                    if self.o.legacy {
                        // css-tree 2.2.1: jump only over a matched block
                        if self.balance.get(balance_end) == Some(&cursor) {
                            cursor = balance_end;
                        }
                    } else if is_block_opener(self.types[cursor]) {
                        cursor = balance_end;
                    }
                }
            }
            cursor += 1;
        }
        self.skip(cursor as isize - self.idx as isize);
    }

    fn raw(&mut self, start_token: usize, u: Until, exclude_ws: bool) -> Node {
        let start_offset = self.token_start_of(start_token);
        self.skip_until_balanced(start_token, u);
        let end_offset = if exclude_ws && self.start > start_offset {
            // getOffsetExcludeWS
            if self.idx > 0 && self.lookup_type(-1) == T::WhiteSpace {
                if self.idx > 1 {
                    self.token_start_of(self.idx - 1)
                } else {
                    self.first_char
                }
            } else {
                self.start
            }
        } else {
            self.start
        };
        Node::Raw(self.src[start_offset..end_offset.max(start_offset)].to_string())
    }

    fn with_fallback(
        &mut self,
        f: impl FnOnce(&mut Self) -> R<Node>,
        fallback: impl FnOnce(&mut Self, usize) -> Node,
    ) -> Node {
        let start = self.idx;
        match f(self) {
            Ok(n) => n,
            Err(()) => {
                self.skip(start as isize - self.idx as isize);
                fallback(self, start)
            }
        }
    }

    // ---- nodes ----

    fn stylesheet(&mut self) -> R<Node> {
        let mut children = Vec::new();
        while !self.eof {
            let child = match self.ty {
                T::WhiteSpace => {
                    self.next();
                    continue;
                }
                T::Comment => {
                    if self.char_at(self.start + 2) != b'!' {
                        self.next();
                        continue;
                    }
                    self.comment()?
                }
                T::Cdo => {
                    self.next();
                    Node::Cdo
                }
                T::Cdc => {
                    self.next();
                    Node::Cdc
                }
                T::AtKeyword => self.with_fallback(
                    |p| p.atrule(false),
                    |p, s| p.raw(s, Until::BalanceEnd, false),
                ),
                _ => self.with_fallback(|p| p.rule(), |p, s| p.raw(s, Until::BalanceEnd, false)),
            };
            children.push(child);
        }
        Ok(Node::StyleSheet(children))
    }

    fn comment(&mut self) -> R<Node> {
        let start = self.start;
        let mut end = self.end;
        self.eat(T::Comment)?;
        if end - start + 2 >= 2
            && end >= 2
            && self.char_at(end - 2) == b'*'
            && self.char_at(end - 1) == b'/'
        {
            end -= 2;
        }
        Ok(Node::Comment(
            self.src[(start + 2).min(end)..end].to_string(),
        ))
    }

    fn rule(&mut self) -> R<Node> {
        let start_token = self.idx;
        let prelude = if self.o.parse_rule_prelude {
            self.with_fallback(
                |p| {
                    let pre = p.selector_list()?;
                    if !p.eof && p.ty != T::LeftCurly {
                        return Err(());
                    }
                    Ok(pre)
                },
                |p, s| p.raw(s, Until::LeftCurly, true),
            )
        } else {
            self.raw(start_token, Until::LeftCurly, true)
        };
        let block = self.block(true)?;
        Ok(Node::Rule {
            prelude: Box::new(prelude),
            block: Box::new(block),
        })
    }

    fn atrule(&mut self, is_declaration: bool) -> R<Node> {
        let start = self.start;
        self.eat(T::AtKeyword)?;
        let name = self.src[start + 1..self.start].to_string();
        let lname = name.to_lowercase();
        let mut prelude = None;
        let mut block = None;
        self.skip_sc();
        if !self.eof && self.ty != T::LeftCurly && self.ty != T::Semicolon {
            let pre = if self.o.parse_atrule_prelude {
                let n = name.clone();
                self.with_fallback(
                    |p| p.atrule_prelude(&n),
                    |p, s| p.raw(s, Until::LeftCurlyOrSemicolon, true),
                )
            } else {
                let i = self.idx;
                self.raw(i, Until::LeftCurlyOrSemicolon, true)
            };
            prelude = Some(Box::new(pre));
            self.skip_sc();
        }
        match self.ty {
            T::Semicolon => self.next(),
            T::LeftCurly => {
                let b = match lname.as_str() {
                    "font-face" | "page" => self.block(true)?,
                    "media" | "supports" if self.o.legacy => self.block(false)?,
                    "media" | "supports" | "container" | "layer" | "scope" | "starting-style"
                    | "nest"
                        if !self.o.legacy =>
                    {
                        self.block(is_declaration)?
                    }
                    _ => {
                        let decl = self.is_declaration_block_atrule();
                        self.block(decl)?
                    }
                };
                block = Some(Box::new(b));
            }
            _ => {}
        }
        Ok(Node::Atrule {
            name,
            prelude,
            block,
        })
    }

    fn is_declaration_block_atrule(&self) -> bool {
        let mut offset = 1;
        loop {
            let t = self.lookup_type(offset);
            if t == T::Eof {
                return false;
            }
            if t == T::RightCurly {
                return true;
            }
            if t == T::LeftCurly || t == T::AtKeyword {
                return false;
            }
            offset += 1;
        }
    }

    fn atrule_prelude(&mut self, name: &str) -> R<Node> {
        let lname = name.to_lowercase();
        self.skip_sc();
        let children = match lname.as_str() {
            "media" => vec![self.media_query_list()?],
            "page" => vec![self.selector_list()?],
            "import" => self.import_prelude()?,
            "supports" => self.supports_condition()?,
            "font-face" => self.read_sequence(Scope::AtrulePrelude)?,
            _ => self.read_sequence(Scope::AtrulePrelude)?,
        };
        self.skip_sc();
        if !self.eof && self.ty != T::LeftCurly && self.ty != T::Semicolon {
            return Err(());
        }
        Ok(Node::AtrulePrelude(children))
    }

    /// `@supports` condition (css-tree Condition('supports') / csso's readSequence).
    fn supports_condition(&mut self) -> R<Vec<Node>> {
        let mut children = Vec::new();
        while !self.eof {
            match self.ty {
                T::Comment | T::WhiteSpace => self.next(),
                T::Ident => children.push(self.identifier()?),
                T::LeftParen => {
                    let n = self.with_fallback(
                        |p| {
                            p.eat(T::LeftParen)?;
                            p.skip_sc();
                            let d = p.declaration()?;
                            if !p.eof {
                                p.eat(T::RightParen)?;
                            }
                            Ok(Node::Parentheses(vec![d]))
                        },
                        |_, _| Node::Cdo,
                    );
                    let n = if n == Node::Cdo {
                        self.with_fallback(
                            |p| {
                                p.eat(T::LeftParen)?;
                                let c = p.supports_condition()?;
                                p.eat(T::RightParen)?;
                                Ok(Node::Parentheses(c))
                            },
                            |p, s| {
                                let _ = s;
                                p.next();
                                let i = p.idx;
                                let raw = p.raw(i, Until::BalanceEnd, false);
                                if !p.eof {
                                    p.next();
                                }
                                Node::Parentheses(vec![raw])
                            },
                        )
                    } else {
                        n
                    };
                    children.push(n);
                }
                T::Function => children.push(self.function(Scope::Value)?),
                _ => break,
            }
        }
        if children.is_empty() {
            return Err(());
        }
        Ok(children)
    }

    fn import_prelude(&mut self) -> R<Vec<Node>> {
        let mut children = Vec::new();
        match self.ty {
            T::String => children.push(self.string()?),
            T::Url | T::Function => children.push(self.url()?),
            _ => return Err(()),
        }
        self.skip_sc();
        if self.lookup_non_ws_type(0) == T::Ident || self.lookup_non_ws_type(0) == T::LeftParen {
            children.push(self.media_query_list()?);
        }
        Ok(children)
    }

    fn media_query_list(&mut self) -> R<Node> {
        let mut children = Vec::new();
        self.skip_sc();
        while !self.eof {
            children.push(self.media_query()?);
            if self.ty != T::Comma {
                break;
            }
            self.next();
        }
        Ok(Node::MediaQueryList(children))
    }

    fn media_query(&mut self) -> R<Node> {
        let mut children = Vec::new();
        self.skip_sc();
        while !self.eof {
            match self.ty {
                T::Comment | T::WhiteSpace => {
                    self.next();
                    continue;
                }
                T::Ident => children.push(self.identifier()?),
                T::LeftParen => children.push(self.media_feature()?),
                _ => break,
            }
        }
        if children.is_empty() {
            return Err(());
        }
        Ok(Node::MediaQuery(children))
    }

    fn media_feature(&mut self) -> R<Node> {
        self.eat(T::LeftParen)?;
        self.skip_sc();
        let name = self.consume(T::Ident)?;
        self.skip_sc();
        let mut value = None;
        if self.ty != T::RightParen {
            self.eat(T::Colon)?;
            self.skip_sc();
            value = Some(Box::new(match self.ty {
                T::Number => {
                    if self.lookup_non_ws_type(1) == T::Delim {
                        self.ratio()?
                    } else {
                        self.number()?
                    }
                }
                T::Dimension => self.dimension()?,
                T::Ident => self.identifier()?,
                _ => return Err(()),
            }));
            self.skip_sc();
        }
        self.eat(T::RightParen)?;
        Ok(Node::MediaFeature { name, value })
    }

    fn ratio(&mut self) -> R<Node> {
        let term = |p: &mut Self| -> R<Node> {
            p.skip_sc();
            match p.ty {
                T::Number => p.number(),
                T::Function => p.function(Scope::Value),
                _ => Err(()),
            }
        };
        let left = term(self)?;
        self.skip_sc();
        let mut right = None;
        if self.is_delim(b'/') {
            self.eat_delim(b'/')?;
            right = Some(Box::new(term(self)?));
        }
        Ok(Node::Ratio {
            left: Box::new(left),
            right,
        })
    }

    fn block(&mut self, is_style_block: bool) -> R<Node> {
        let mut children = Vec::new();
        self.eat(T::LeftCurly)?;
        while !self.eof {
            match self.ty {
                T::RightCurly => break,
                T::WhiteSpace | T::Comment => self.next(),
                T::AtKeyword => {
                    let n = self.with_fallback(
                        |p| p.atrule(is_style_block),
                        |p, s| p.raw(s, Until::BalanceEnd, true),
                    );
                    children.push(n);
                }
                _ => {
                    if is_style_block && !self.o.legacy && self.is_delim(b'&') {
                        let n = self
                            .with_fallback(|p| p.rule(), |p, s| p.raw(s, Until::BalanceEnd, true));
                        children.push(n);
                    } else if is_style_block {
                        children.push(self.consume_declaration());
                    } else {
                        let n = self
                            .with_fallback(|p| p.rule(), |p, s| p.raw(s, Until::BalanceEnd, true));
                        children.push(n);
                    }
                }
            }
        }
        if !self.eof {
            self.eat(T::RightCurly)?;
        }
        Ok(Node::Block(children))
    }

    fn consume_declaration(&mut self) -> Node {
        if self.ty == T::Semicolon {
            let i = self.idx;
            return self.raw(i, Until::SemicolonIncluded, true);
        }
        let n = self.with_fallback(
            |p| p.declaration(),
            |p, s| p.raw(s, Until::SemicolonIncluded, true),
        );
        if self.ty == T::Semicolon {
            self.next();
        }
        n
    }

    fn declaration_list(&mut self) -> R<Node> {
        let mut children = Vec::new();
        while !self.eof {
            match self.ty {
                T::WhiteSpace | T::Comment | T::Semicolon => self.next(),
                T::AtKeyword if !self.o.legacy => {
                    let n = self.with_fallback(
                        |p| p.atrule(true),
                        |p, s| p.raw(s, Until::SemicolonIncluded, true),
                    );
                    children.push(n);
                }
                _ => {
                    let n = if !self.o.legacy && self.is_delim(b'&') {
                        self.with_fallback(
                            |p| p.rule(),
                            |p, s| p.raw(s, Until::SemicolonIncluded, true),
                        )
                    } else {
                        self.with_fallback(
                            |p| p.declaration(),
                            |p, s| p.raw(s, Until::SemicolonIncluded, true),
                        )
                    };
                    children.push(n);
                }
            }
        }
        Ok(Node::DeclarationList(children))
    }

    fn declaration(&mut self) -> R<Node> {
        let start_token = self.idx;
        let property = self.read_property()?;
        let custom = property.starts_with("--");
        let parse_value = if custom {
            self.o.parse_custom_property
        } else {
            self.o.parse_value
        };
        self.skip_sc();
        self.eat(T::Colon)?;
        let value_start = self.idx;
        if !custom {
            self.skip_sc();
        }
        let exclude_ws = !custom;
        let mut value = if parse_value {
            self.with_fallback(
                |p| {
                    let start = p.idx;
                    let v = p.value()?;
                    if !matches!(v, Node::Raw(_))
                        && !p.eof
                        && p.ty != T::Semicolon
                        && !p.is_delim(b'!')
                        && !p.is_balance_edge(start)
                    {
                        return Err(());
                    }
                    Ok(v)
                },
                |p, s| p.raw(s, Until::ExclamationOrSemicolon, exclude_ws),
            )
        } else {
            let i = self.idx;
            self.raw(i, Until::ExclamationOrSemicolon, exclude_ws)
        };
        if custom
            && let Node::Value(ch) = &mut value
            && ch.is_empty()
        {
            let mut off = value_start as isize - self.idx as isize;
            while off <= 0 {
                if self.lookup_type(off) == T::WhiteSpace {
                    ch.push(Node::WhiteSpace(" ".into()));
                    break;
                }
                off += 1;
            }
        }
        let mut important = Important::No;
        if self.is_delim(b'!') {
            self.next();
            self.skip_sc();
            let imp = self.consume(T::Ident)?;
            important = if imp == "important" {
                Important::Yes
            } else {
                Important::Other(imp)
            };
            self.skip_sc();
        }
        if !self.eof && self.ty != T::Semicolon && !self.is_balance_edge(start_token) {
            return Err(());
        }
        Ok(Node::Declaration {
            important,
            property,
            value: Box::new(value),
        })
    }

    fn read_property(&mut self) -> R<String> {
        let start = self.start;
        if self.ty == T::Delim {
            match self.char_at(self.start) {
                b'*' | b'$' | b'+' | b'#' | b'&' => self.next(),
                b'/' => {
                    self.next();
                    if self.is_delim(b'/') {
                        self.next();
                    }
                }
                _ => {}
            }
        }
        if self.ty == T::Hash {
            self.eat(T::Hash)?;
        } else {
            self.eat(T::Ident)?;
        }
        Ok(self.substr_to_cursor(start))
    }

    fn value(&mut self) -> R<Node> {
        Ok(Node::Value(self.read_sequence(Scope::Value)?))
    }

    fn read_sequence(&mut self, scope: Scope) -> R<Vec<Node>> {
        let mut children: Vec<Node> = Vec::new();
        let mut space = false;
        while !self.eof {
            match self.ty {
                T::Comment => {
                    self.next();
                    continue;
                }
                T::WhiteSpace => {
                    space = true;
                    self.next();
                    continue;
                }
                _ => {}
            }
            let child = match scope {
                Scope::Selector => self.selector_node()?,
                _ => self.default_node(scope)?,
            };
            let Some(mut child) = child else { break };
            if space {
                self.on_whitespace(scope, Some(&mut child), &mut children);
                space = false;
            }
            children.push(child);
        }
        if space {
            self.on_whitespace(scope, None, &mut children);
        }
        Ok(children)
    }

    fn on_whitespace(&self, scope: Scope, next: Option<&mut Node>, children: &mut Vec<Node>) {
        match scope {
            Scope::Selector => {
                let last_ok = children
                    .last()
                    .is_some_and(|l| !matches!(l, Node::Combinator(_)));
                let next_ok = next
                    .as_ref()
                    .is_some_and(|n| !matches!(n, Node::Combinator(_)));
                if last_ok && next_ok {
                    children.push(Node::Combinator(" ".into()));
                }
            }
            Scope::Value => {
                let is_pm = |n: &Node| matches!(n, Node::Operator(v) if v.ends_with('-') || v.ends_with('+'));
                if let Some(n) = next
                    && is_pm(n)
                    && let Node::Operator(v) = n
                {
                    v.insert(0, ' ');
                }
                if let Some(last) = children.last_mut()
                    && is_pm(last)
                    && let Node::Operator(v) = last
                {
                    v.push(' ');
                }
            }
            Scope::AtrulePrelude => {}
        }
    }

    fn default_node(&mut self, scope: Scope) -> R<Option<Node>> {
        Ok(Some(match self.ty {
            T::Hash => self.hash()?,
            T::Comma => self.operator()?,
            T::LeftParen => {
                self.eat(T::LeftParen)?;
                let ch = self.read_sequence(scope)?;
                if !self.eof {
                    self.eat(T::RightParen)?;
                }
                Node::Parentheses(ch)
            }
            T::LeftSquare => {
                self.eat(T::LeftSquare)?;
                let ch = self.read_sequence(scope)?;
                if !self.eof {
                    self.eat(T::RightSquare)?;
                }
                Node::Brackets(ch)
            }
            T::String => self.string()?,
            T::Dimension => self.dimension()?,
            T::Percentage => self.percentage()?,
            T::Number => self.number()?,
            T::Function => {
                if tk::cmp_str(self.s, self.start, self.end, "url(") {
                    self.url()?
                } else {
                    self.function(scope)?
                }
            }
            T::Url => self.url()?,
            T::Ident => {
                if self.char_at(self.start).eq_ignore_ascii_case(&b'u')
                    && self.char_at(self.start + 1) == b'+'
                {
                    self.unicode_range()?
                } else {
                    self.identifier()?
                }
            }
            T::Delim => {
                let c = self.char_at(self.start);
                if matches!(c, b'/' | b'*' | b'+' | b'-') {
                    self.operator()?
                } else if c == b'#' {
                    return Err(());
                } else {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }))
    }

    fn unicode_range(&mut self) -> R<Node> {
        // ponytail: consumes the token run without css-tree's validation
        let start = self.start;
        self.next();
        loop {
            match self.ty {
                T::Number | T::Dimension | T::Ident => self.next(),
                T::Delim if matches!(self.char_at(self.start), b'?' | b'+' | b'-') => self.next(),
                _ => break,
            }
        }
        Ok(Node::UnicodeRange(self.substr_to_cursor(start)))
    }

    fn identifier(&mut self) -> R<Node> {
        Ok(Node::Identifier(self.consume(T::Ident)?))
    }
    fn number(&mut self) -> R<Node> {
        Ok(Node::Number(self.consume(T::Number)?))
    }
    fn consume_number(&mut self, t: T) -> R<String> {
        let end = tk::consume_number(self.s, self.start);
        let n = self.src[self.start..end].to_string();
        self.eat(t)?;
        Ok(n)
    }
    fn dimension(&mut self) -> R<Node> {
        let start = self.start;
        let value = self.consume_number(T::Dimension)?;
        let unit = self.src[start + value.len()..self.start].to_string();
        Ok(Node::Dimension { value, unit })
    }
    fn percentage(&mut self) -> R<Node> {
        Ok(Node::Percentage(self.consume_number(T::Percentage)?))
    }
    fn hash(&mut self) -> R<Node> {
        let start = self.start;
        self.eat(T::Hash)?;
        Ok(Node::Hash(self.src[start + 1..self.start].to_string()))
    }
    fn string(&mut self) -> R<Node> {
        Ok(Node::Str(tk::decode_string(&self.consume(T::String)?)))
    }
    fn operator(&mut self) -> R<Node> {
        let start = self.start;
        self.next();
        Ok(Node::Operator(self.substr_to_cursor(start)))
    }
    fn url(&mut self) -> R<Node> {
        let value = match self.ty {
            T::Url => tk::decode_url(&self.consume(T::Url)?),
            T::Function => {
                if !tk::cmp_str(self.s, self.start, self.end, "url(") {
                    return Err(());
                }
                self.eat(T::Function)?;
                self.skip_sc();
                let v = tk::decode_string(&self.consume(T::String)?);
                self.skip_sc();
                if !self.eof {
                    self.eat(T::RightParen)?;
                }
                v
            }
            _ => return Err(()),
        };
        Ok(Node::Url(value))
    }

    fn function(&mut self, scope: Scope) -> R<Node> {
        let name = self.consume_function_name()?;
        let lname = name.to_lowercase();
        let children = if scope == Scope::Value && lname == "var" {
            self.var_fn()?
        } else if scope == Scope::Value && lname == "expression" {
            vec![self.raw(self.idx, Until::BalanceEnd, false)]
        } else {
            self.read_sequence(scope)?
        };
        if !self.eof {
            self.eat(T::RightParen)?;
        }
        Ok(Node::Function { name, children })
    }

    fn var_fn(&mut self) -> R<Vec<Node>> {
        let mut children = Vec::new();
        self.skip_sc();
        children.push(self.identifier()?);
        self.skip_sc();
        if self.ty == T::Comma {
            children.push(self.operator()?);
            let start_index = self.idx;
            let mut value = if self.o.parse_custom_property {
                self.value()?
            } else {
                let i = self.idx;
                self.raw(i, Until::ExclamationOrSemicolon, false)
            };
            if let Node::Value(ch) = &mut value
                && ch.is_empty()
            {
                let mut off = start_index as isize - self.idx as isize;
                while off <= 0 {
                    if self.lookup_type(off) == T::WhiteSpace {
                        ch.push(Node::WhiteSpace(" ".into()));
                        break;
                    }
                    off += 1;
                }
            }
            children.push(value);
        }
        Ok(children)
    }

    // ---- selectors ----

    fn selector_list(&mut self) -> R<Node> {
        let mut children = Vec::new();
        while !self.eof {
            children.push(self.selector()?);
            if self.ty == T::Comma {
                self.next();
                continue;
            }
            break;
        }
        Ok(Node::SelectorList(children))
    }

    fn selector(&mut self) -> R<Node> {
        let children = self.read_sequence(Scope::Selector)?;
        if children.is_empty() {
            return Err(());
        }
        Ok(Node::Selector(children))
    }

    fn selector_node(&mut self) -> R<Option<Node>> {
        Ok(Some(match self.ty {
            T::LeftSquare => self.attribute_selector()?,
            T::Hash => {
                let start = self.start;
                self.eat(T::Hash)?;
                Node::IdSelector(self.src[start + 1..self.start].to_string())
            }
            T::Colon => {
                if self.lookup_type(1) == T::Colon {
                    self.pseudo(true)?
                } else {
                    self.pseudo(false)?
                }
            }
            T::Ident => self.type_selector()?,
            T::Number | T::Percentage => self.percentage()?,
            T::Dimension => {
                if self.char_at(self.start) == b'.' {
                    return Err(());
                }
                return Ok(None);
            }
            T::Delim => match self.char_at(self.start) {
                b'+' | b'>' | b'~' | b'/' => self.combinator()?,
                b'.' => {
                    self.eat_delim(b'.')?;
                    Node::ClassSelector(self.consume(T::Ident)?)
                }
                b'*' | b'|' => self.type_selector()?,
                b'#' => return Err(()),
                b'&' if !self.o.legacy => {
                    self.next();
                    Node::NestingSelector
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    fn type_selector(&mut self) -> R<Node> {
        let start = self.start;
        let eat_ident_or_asterisk = |p: &mut Self| -> R<()> {
            if p.ty != T::Ident && !p.is_delim(b'*') {
                return Err(());
            }
            p.next();
            Ok(())
        };
        if self.is_delim(b'|') {
            self.next();
            eat_ident_or_asterisk(self)?;
        } else {
            eat_ident_or_asterisk(self)?;
            if self.is_delim(b'|') {
                self.next();
                eat_ident_or_asterisk(self)?;
            }
        }
        Ok(Node::TypeSelector(self.substr_to_cursor(start)))
    }

    fn combinator(&mut self) -> R<Node> {
        let start = self.start;
        match self.char_at(self.start) {
            b'>' | b'+' | b'~' => self.next(),
            b'/' => {
                self.next();
                if self.ty != T::Ident || !self.lookup_value(0, "deep") {
                    return Err(());
                }
                self.next();
                self.eat_delim(b'/')?;
            }
            _ => return Err(()),
        }
        Ok(Node::Combinator(self.substr_to_cursor(start)))
    }

    fn attribute_selector(&mut self) -> R<Node> {
        self.eat(T::LeftSquare)?;
        self.skip_sc();
        // getAttributeName
        if self.eof {
            return Err(());
        }
        let start = self.start;
        let mut expect_ident = false;
        if self.is_delim(b'*') {
            expect_ident = true;
            self.next();
        } else if !self.is_delim(b'|') {
            self.eat(T::Ident)?;
        }
        if self.is_delim(b'|') {
            if self.char_at(self.start + 1) != b'=' {
                self.next();
                self.eat(T::Ident)?;
            } else if expect_ident {
                return Err(());
            }
        } else if expect_ident {
            return Err(());
        }
        let name = self.substr_to_cursor(start);
        self.skip_sc();
        let mut matcher = None;
        let mut value = None;
        let mut flags = None;
        if self.ty != T::RightSquare {
            if self.ty != T::Ident {
                let mstart = self.start;
                let code = self.char_at(mstart);
                if !matches!(code, b'=' | b'~' | b'^' | b'$' | b'*' | b'|') {
                    return Err(());
                }
                self.next();
                if code != b'=' {
                    if !self.is_delim(b'=') {
                        return Err(());
                    }
                    self.next();
                }
                matcher = Some(self.substr_to_cursor(mstart));
                self.skip_sc();
                value = Some(Box::new(if self.ty == T::String {
                    self.string()?
                } else {
                    self.identifier()?
                }));
                self.skip_sc();
            }
            if self.ty == T::Ident {
                flags = Some(self.consume(T::Ident)?);
                self.skip_sc();
            }
        }
        self.eat(T::RightSquare)?;
        Ok(Node::AttributeSelector {
            name,
            matcher,
            value,
            flags,
        })
    }

    fn pseudo(&mut self, element: bool) -> R<Node> {
        self.eat(T::Colon)?;
        if element {
            self.eat(T::Colon)?;
        }
        let (name, children) = if self.ty == T::Function {
            let name = self.consume_function_name()?;
            let lname = name.to_lowercase();
            let children = if !self.o.legacy && self.lookup_non_ws_type(0) == T::RightParen {
                vec![]
            } else if matches!(
                lname.as_str(),
                "has" | "matches" | "is" | "-moz-any" | "-webkit-any" | "where" | "not"
            ) {
                self.skip_sc();
                let c = vec![self.selector_list()?];
                self.skip_sc();
                c
            } else if matches!(lname.as_str(), "slotted" | "host" | "host-context") {
                self.skip_sc();
                let c = vec![self.selector()?];
                self.skip_sc();
                c
            } else if lname == "dir" {
                self.skip_sc();
                let c = vec![self.identifier()?];
                self.skip_sc();
                c
            } else {
                // ponytail: nth-* and lang() arguments are kept as Raw instead of AnPlusB nodes
                let i = self.idx;
                vec![self.raw(i, Until::BalanceEnd, false)]
            };
            self.eat(T::RightParen)?;
            (name, Some(children))
        } else {
            (self.consume(T::Ident)?, None)
        };
        Ok(if element {
            Node::PseudoElementSelector { name, children }
        } else {
            Node::PseudoClassSelector { name, children }
        })
    }
}
