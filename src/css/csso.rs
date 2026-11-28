//! Port of csso 5.0.5 (`minify` / `minifyBlock`) as used by svgo's
//! minifyStyles: clean, replace (value compression) and restructure.

use super::csso_data::{
    DROP_SHADOW_COLOR, GRADIENT_COLOR, HEX_TO_NAME, IDENT_IS_COLOR, MULTI_TOKEN_COLOR, NAME_TO_HEX,
    ZERO_PERCENT_IS_LENGTH,
};
use super::generator::{Flavor, generate};
use super::parser::{Context, Important, Node, Options, parse};
use crate::js;
use std::collections::{HashMap, HashSet};

pub struct Usage {
    pub tags: Option<Vec<String>>,
    pub ids: Option<Vec<String>>,
    pub classes: Option<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Comments {
    Exclamation,
    FirstExclamation,
    None,
}

#[derive(Clone, Copy)]
pub struct MinifyOptions {
    pub restructure: bool,
    pub force_media_merge: bool,
    pub comments: Comments,
}

impl Default for MinifyOptions {
    fn default() -> Self {
        MinifyOptions {
            restructure: true,
            force_media_merge: false,
            comments: Comments::Exclamation,
        }
    }
}

struct UsageIndex {
    tags: Option<HashSet<String>>,
    ids: Option<HashSet<String>>,
    classes: Option<HashSet<String>>,
}

fn build_usage(u: Option<&Usage>) -> Option<UsageIndex> {
    let u = u?;
    let tags = u
        .tags
        .as_ref()
        .map(|t| t.iter().map(|s| s.to_lowercase()).collect());
    let ids = u.ids.as_ref().map(|t| t.iter().cloned().collect());
    let classes = u.classes.as_ref().map(|t| t.iter().cloned().collect());
    if tags.is_none() && ids.is_none() && classes.is_none() {
        return None;
    }
    Some(UsageIndex { tags, ids, classes })
}

fn legacy() -> Options {
    Options {
        legacy: true,
        ..Default::default()
    }
}

fn css_gen(n: &Node) -> String {
    generate(n, Flavor::Csso)
}

pub type CssoResult = Result<String, String>;

/// `csso.minify(css, { usage, ...options }).css`
pub fn minify(css: &str, usage: Option<&Usage>, o: MinifyOptions) -> CssoResult {
    let usage = build_usage(usage);
    let Some(Node::StyleSheet(mut input)) = parse(css, Context::StyleSheet, legacy()) else {
        return Err("csso: parse error".into());
    };
    let mut output: Vec<Node> = Vec::new();
    let mut special = o.comments;
    let mut first_atrules_allowed = true;
    loop {
        // readChunk
        let mut children = Vec::new();
        let mut non_space = false;
        let mut protected: Option<Node> = None;
        while !input.is_empty() {
            if let Node::Comment(v) = &input[0] {
                if special == Comments::None || !v.starts_with('!') {
                    input.remove(0);
                    continue;
                }
                if non_space || protected.is_some() {
                    break;
                }
                protected = Some(input.remove(0));
                continue;
            }
            if !matches!(input[0], Node::WhiteSpace(_)) {
                non_space = true;
            }
            children.push(input.remove(0));
        }
        let children = compress_chunk(children, first_atrules_allowed, &o, usage.as_ref(), None)?;
        if let Some(c) = protected {
            if !output.is_empty() {
                output.push(Node::Raw("\n".into()));
            }
            output.push(c);
            if !children.is_empty() {
                output.push(Node::Raw("\n".into()));
            }
        }
        if first_atrules_allowed && !children.is_empty() {
            let last = children.last().unwrap();
            if !matches!(last, Node::Atrule { name, .. } if name == "import" || name == "charset") {
                first_atrules_allowed = false;
            }
        }
        if special != Comments::Exclamation {
            special = Comments::None;
        }
        output.extend(children);
        if input.is_empty() {
            break;
        }
    }
    Ok(css_gen(&Node::StyleSheet(output)))
}

/// `csso.minifyBlock(css, options).css`
pub fn minify_block(css: &str, o: MinifyOptions) -> CssoResult {
    let Some(decls) = parse(css, Context::DeclarationList, legacy()) else {
        return Err("csso: parse error".into());
    };
    let rule = Node::Rule {
        prelude: Box::new(Node::SelectorList(vec![Node::Selector(vec![
            Node::TypeSelector("x".into()),
        ])])),
        block: Box::new(decls),
    };
    let mut out_block = None;
    compress_chunk(vec![rule], true, &o, None, Some(&mut out_block))?;
    Ok(css_gen(&out_block.unwrap_or(Node::DeclarationList(vec![]))))
}

fn compress_chunk(
    children: Vec<Node>,
    first_atrules_allowed: bool,
    o: &MinifyOptions,
    usage: Option<&UsageIndex>,
    block_out: Option<&mut Option<Node>>,
) -> Result<Vec<Node>, String> {
    let mut ss = children;
    let mut st = CleanState {
        first_atrules_allowed,
    };
    clean_list(
        &mut ss,
        &mut st,
        &CCtx::default(),
        ListKind::Stylesheet,
        usage,
    );
    replace_list(&mut ss, &RCtx::default());
    let is_block = block_out.is_some();
    if o.restructure {
        let mut r = Restructure::build(ss, is_block);
        r.run(o.force_media_merge)?;
        let (nodes, block) = r.into_nodes();
        if let Some(out) = block_out {
            *out = block;
        }
        return Ok(nodes);
    }
    if let Some(out) = block_out {
        // without restructuring the wrapped block is read straight back
        *out = ss.iter().find_map(|n| match n {
            Node::Rule { block, .. } => Some((**block).clone()),
            _ => None,
        });
        if out.is_none() {
            *out = Some(Node::DeclarationList(vec![]));
        }
    }
    Ok(ss)
}

// ---------------------------------------------------------------- names

fn vendor_prefix(s: &str, offset: usize) -> &str {
    let b = s.as_bytes();
    if b.len() >= offset + 3
        && b[offset] == b'-'
        && b[offset + 1] != b'-'
        && let Some(i) = s[offset + 2..].find('-')
    {
        return &s[offset..offset + 2 + i + 1];
    }
    ""
}

/// css-tree `keyword(name).basename`
fn keyword_basename(name: &str) -> String {
    let n = name.to_lowercase();
    let custom = n.starts_with("--");
    let v = if custom { "" } else { vendor_prefix(&n, 0) };
    n[v.len()..].to_string()
}

fn keyword_vendor(name: &str) -> String {
    let n = name.to_lowercase();
    if n.starts_with("--") {
        String::new()
    } else {
        vendor_prefix(&n, 0).to_string()
    }
}

struct Prop {
    basename: String,
    prefix: String,
    custom: bool,
}

/// css-tree `property(name)`
fn property(p: &str) -> Prop {
    let b = p.as_bytes();
    let hack = match b.first() {
        Some(b'/') => {
            if b.get(1) == Some(&b'/') {
                "//"
            } else {
                "/"
            }
        }
        Some(b'_') => "_",
        Some(b'*') => "*",
        Some(b'$') => "$",
        Some(b'#') => "#",
        Some(b'+') => "+",
        Some(b'&') => "&",
        _ => "",
    };
    let custom = p.len() >= hack.len() + 2 && p[hack.len()..].starts_with("--");
    let name = if custom {
        p.to_string()
    } else {
        p.to_lowercase()
    };
    let vendor = if custom {
        ""
    } else {
        vendor_prefix(&name, hack.len())
    };
    let plen = hack.len() + vendor.len();
    Prop {
        basename: name[plen..].to_string(),
        prefix: name[..plen].to_string(),
        custom,
    }
}

// ---------------------------------------------------------------- clean

#[derive(Clone, Copy, PartialEq)]
enum ListKind {
    Stylesheet,
    Block,
    Other,
}

struct CleanState {
    first_atrules_allowed: bool,
}

#[derive(Clone, Default)]
struct CCtx {
    atrule_name: Option<String>,
}

fn has_no_children(n: Option<&Node>) -> bool {
    match n {
        None => true,
        Some(n) => n.children().is_none_or(|c| c.is_empty()),
    }
}

fn clean_list(
    list: &mut Vec<Node>,
    st: &mut CleanState,
    ctx: &CCtx,
    kind: ListKind,
    usage: Option<&UsageIndex>,
) {
    let mut i = 0;
    while i < list.len() {
        clean_children(&mut list[i], st, ctx, usage);
        let remove = match &list[i] {
            Node::Atrule {
                name,
                prelude,
                block,
            } => {
                let mut rm = false;
                if let Some(b) = block {
                    st.first_atrules_allowed = false;
                    if has_no_children(Some(b)) {
                        rm = true;
                    }
                }
                if !rm {
                    match name.as_str() {
                        "charset" => rm = has_no_children(prelude.as_deref()) || i > 0,
                        "import" => {
                            if !st.first_atrules_allowed {
                                rm = true;
                            } else {
                                for j in (0..i).rev() {
                                    if matches!(&list[j], Node::Atrule { name, .. } if name == "import" || name == "charset")
                                    {
                                        continue;
                                    }
                                    st.first_atrules_allowed = false;
                                    rm = true;
                                    break;
                                }
                            }
                        }
                        _ => {
                            let b = keyword_basename(name);
                            if (b == "keyframes" || b == "media" || b == "supports")
                                && (has_no_children(prelude.as_deref())
                                    || has_no_children(block.as_deref()))
                            {
                                rm = true;
                            }
                        }
                    }
                }
                rm
            }
            Node::Comment(_) | Node::WhiteSpace(_) => true,
            Node::Raw(_) => kind == ListKind::Stylesheet || kind == ListKind::Block,
            Node::Declaration { value, .. } => {
                matches!(**value, Node::Value(ref c) if c.is_empty())
            }
            Node::Rule { prelude, block } => {
                has_no_children(Some(prelude)) || has_no_children(Some(block))
            }
            Node::TypeSelector(n) => {
                n == "*"
                    && list.get(i + 1).is_some_and(|nx| {
                        matches!(
                            nx,
                            Node::IdSelector(_)
                                | Node::ClassSelector(_)
                                | Node::AttributeSelector { .. }
                                | Node::PseudoClassSelector { .. }
                                | Node::PseudoElementSelector { .. }
                        )
                    })
            }
            _ => false,
        };
        // custom property raw trim
        if let Node::Declaration {
            property: p, value, ..
        } = &mut list[i]
            && property(p).custom
            && let Node::Raw(v) = &mut **value
            && v.chars().any(|c| !js::is_space(c))
        {
            *v = js::trim(v).to_string();
        }
        // usage filtering for rules
        let mut remove = remove;
        if !remove
            && let (Node::Rule { prelude, .. }, Some(u)) = (&mut list[i], usage)
            && !ctx
                .atrule_name
                .as_deref()
                .is_some_and(|a| keyword_basename(a) == "keyframes")
        {
            clean_unused(prelude, u);
            if has_no_children(Some(prelude)) {
                remove = true;
            }
        }
        if remove {
            list.remove(i);
        } else {
            i += 1;
        }
    }
}

fn clean_children(node: &mut Node, st: &mut CleanState, ctx: &CCtx, usage: Option<&UsageIndex>) {
    match node {
        Node::Atrule {
            name,
            prelude,
            block,
        } => {
            let c = CCtx {
                atrule_name: Some(name.clone()),
            };
            if let Some(p) = prelude {
                clean_children(p, st, &c, usage);
            }
            if let Some(b) = block {
                clean_children(b, st, &c, usage);
            }
        }
        Node::Rule { prelude, block } => {
            clean_children(prelude, st, ctx, usage);
            clean_children(block, st, ctx, usage);
        }
        Node::Declaration { value, .. } => clean_children(value, st, ctx, usage),
        Node::AttributeSelector { value: Some(v), .. } => clean_children(v, st, ctx, usage),
        Node::MediaFeature { value: Some(v), .. } => clean_children(v, st, ctx, usage),
        Node::Ratio { left, right } => {
            clean_children(left, st, ctx, usage);
            if let Some(r) = right {
                clean_children(r, st, ctx, usage);
            }
        }
        _ => {
            let kind = match node {
                Node::Block(_) => ListKind::Block,
                Node::StyleSheet(_) => ListKind::Stylesheet,
                _ => ListKind::Other,
            };
            if let Some(c) = node.children_mut() {
                clean_list(c, st, ctx, kind, usage);
            }
        }
    }
}

/// csso clean/Rule.js `cleanUnused`; returns true when the list became empty.
fn clean_unused(list: &mut Node, u: &UsageIndex) -> bool {
    if let Some(children) = list.children_mut() {
        children.retain_mut(|sel| !selector_unused(sel, u, true));
        return children.is_empty();
    }
    false
}

fn selector_unused(node: &mut Node, u: &UsageIndex, top: bool) -> bool {
    // walk(selector) visiting nodes not nested in another SelectorList
    let mut remove = false;
    let children: &mut Vec<Node> = match node {
        Node::Selector(c) => c,
        _ => return false,
    };
    for n in children.iter_mut() {
        match n {
            Node::ClassSelector(name) => {
                if u.classes
                    .as_ref()
                    .is_some_and(|c| !c.contains(name.as_str()))
                {
                    remove = true;
                }
            }
            Node::IdSelector(name) => {
                if u.ids.as_ref().is_some_and(|c| !c.contains(name.as_str())) {
                    remove = true;
                }
            }
            Node::TypeSelector(name) => {
                if !name.ends_with('*')
                    && u.tags
                        .as_ref()
                        .is_some_and(|c| !c.contains(&name.to_lowercase()))
                {
                    remove = true;
                }
            }
            Node::PseudoClassSelector {
                name,
                children: Some(ch),
            }
            | Node::PseudoElementSelector {
                name,
                children: Some(ch),
            } => {
                let is_not = name.to_lowercase() == "not";
                for c in ch.iter_mut() {
                    if let Node::SelectorList(_) = c
                        && !is_not
                        && clean_unused(c, u)
                    {
                        remove = true;
                    }
                }
            }
            _ => {}
        }
    }
    let _ = top;
    remove
}

// ---------------------------------------------------------------- replace

#[derive(Clone, Default)]
struct RCtx {
    declaration: Option<String>,
    function: Option<String>,
    atrule_prelude: bool,
    /// number of terms in the enclosing declaration Value
    value_len: usize,
    /// the enclosing function is a gradient whose arguments look valid
    valid_gradient: bool,
}

fn is_color_term(n: &Node) -> bool {
    match n {
        Node::Identifier(i) => {
            let l = i.to_lowercase();
            l == "transparent" || l == "currentcolor" || NAME_TO_HEX.iter().any(|(k, _)| *k == l)
        }
        Node::Hash(h) => {
            matches!(h.len(), 3 | 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())
        }
        Node::Function { name, .. } => matches!(
            name.to_lowercase().as_str(),
            "rgb"
                | "rgba"
                | "hsl"
                | "hsla"
                | "hwb"
                | "lab"
                | "lch"
                | "oklab"
                | "oklch"
                | "color"
                | "color-mix"
        ),
        _ => false,
    }
}

fn is_length_percentage(n: &Node) -> bool {
    matches!(n, Node::Dimension { .. } | Node::Percentage(_))
        || matches!(n, Node::Number(v) if v == "0")
}

/// Rough `<linear-gradient()>` / `<radial-gradient()>` argument check standing
/// in for csso's lexer match (only decides whether color keywords get
/// compressed inside gradients).
fn is_valid_gradient(name: &str, children: &[Node]) -> bool {
    let lname = name.to_lowercase();
    let base = lname
        .strip_prefix(vendor_prefix(&lname, 0))
        .unwrap_or(&lname);
    let linear = matches!(base, "linear-gradient" | "repeating-linear-gradient");
    let radial = matches!(
        base,
        "radial-gradient"
            | "repeating-radial-gradient"
            | "conic-gradient"
            | "repeating-conic-gradient"
    );
    if !linear && !radial {
        return false;
    }
    let groups: Vec<&[Node]> = children
        .split(|n| matches!(n, Node::Operator(v) if v == ","))
        .collect();
    let is_stop = |g: &[Node]| {
        !g.is_empty()
            && g.len() <= 3
            && is_color_term(&g[0])
            && g[1..].iter().all(is_length_percentage)
    };
    let mut rest = &groups[..];
    if let Some(first) = groups.first()
        && !is_stop(first)
    {
        let ok = if linear {
            match first {
                [Node::Dimension { unit, .. }] => matches!(
                    unit.to_lowercase().as_str(),
                    "deg" | "grad" | "rad" | "turn"
                ),
                [Node::Number(v)] => v == "0",
                [Node::Identifier(to), sides @ ..]
                    if to.eq_ignore_ascii_case("to") && (1..=2).contains(&sides.len()) =>
                {
                    let axis = |n: &Node| match n {
                        Node::Identifier(i) => match i.to_lowercase().as_str() {
                            "left" | "right" => Some(0),
                            "top" | "bottom" => Some(1),
                            _ => None,
                        },
                        _ => None,
                    };
                    let a: Vec<Option<u8>> = sides.iter().map(axis).collect();
                    a.iter().all(Option::is_some) && (a.len() == 1 || a[0] != a[1])
                }
                _ => false,
            }
        } else {
            true
        };
        if !ok {
            return false;
        }
        rest = &groups[1..];
    }
    rest.len() >= 2 && rest.iter().all(|g| is_stop(g))
}

/// Approximates csso's `lexer.matchDeclaration(decl).isType(node, 'color')`
/// for a color keyword, with property tables probed from csso's lexer.
fn ident_is_color(ctx: &RCtx, property: &str) -> bool {
    let p = property.to_lowercase();
    let p = p.as_str();
    match ctx.function.as_deref() {
        None if ctx.value_len == 1 => IDENT_IS_COLOR.contains(&p),
        None => MULTI_TOKEN_COLOR.contains(&p),
        Some(_) if ctx.valid_gradient => GRADIENT_COLOR.contains(&p),
        Some(f) if f.eq_ignore_ascii_case("drop-shadow") => DROP_SHADOW_COLOR.contains(&p),
        Some(_) => false,
    }
}

fn pack_number(value: &str) -> String {
    // /^(?:\+|(-))?0*(\d*)(?:\.0*|(\.\d*?)0*)?$/ -> '$1$2$3'
    let b = value.as_bytes();
    let mut i = 0;
    let mut sign = "";
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        if b[i] == b'-' {
            sign = "-";
        }
        i += 1;
    }
    while i < b.len() && b[i] == b'0' {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int = &value[int_start..i];
    let mut frac = "";
    if i < b.len() {
        if b[i] != b'.' {
            return fix_empty(value.to_string());
        }
        let f = &value[i + 1..];
        if !f.bytes().all(|c| c.is_ascii_digit()) {
            return fix_empty(value.to_string());
        }
        let trimmed = f.trim_end_matches('0');
        if !trimmed.is_empty() {
            frac = &value[i..i + 1 + trimmed.len()];
        }
    }
    fix_empty(format!("{}{}{}", sign, int, frac))
}

fn fix_empty(v: String) -> String {
    if v.is_empty() || v == "-" {
        "0".into()
    } else {
        v
    }
}

fn replace_list(list: &mut [Node], ctx: &RCtx) {
    let mut i = 0;
    while i < list.len() {
        replace_children(&mut list[i], ctx);
        if replace_leave(list, i, ctx) {
            i += 1;
        }
    }
}

fn replace_opt(node: &mut Box<Node>, ctx: &RCtx) {
    replace_children(node, ctx);
    let mut v = vec![std::mem::replace(&mut **node, Node::Cdo)];
    replace_leave(&mut v, 0, ctx);
    **node = v.pop().unwrap_or(Node::Cdo);
}

fn replace_children(node: &mut Node, ctx: &RCtx) {
    match node {
        Node::Atrule { prelude, block, .. } => {
            if let Some(p) = prelude {
                let c = RCtx {
                    atrule_prelude: false,
                    ..ctx.clone()
                };
                replace_opt(p, &c);
            }
            if let Some(b) = block {
                replace_opt(b, ctx);
            }
        }
        Node::AtrulePrelude(ch) => {
            let c = RCtx {
                atrule_prelude: true,
                ..ctx.clone()
            };
            replace_list(ch, &c);
        }
        Node::Rule { prelude, block } => {
            replace_opt(prelude, ctx);
            replace_opt(block, ctx);
        }
        Node::Declaration {
            value, property, ..
        } => {
            let c = RCtx {
                declaration: Some(property.clone()),
                ..ctx.clone()
            };
            replace_opt(value, &c);
        }
        Node::Function { name, children } => {
            let c = RCtx {
                function: Some(name.clone()),
                valid_gradient: is_valid_gradient(name, children),
                ..ctx.clone()
            };
            replace_list(children, &c);
        }
        Node::Value(children) => {
            let c = RCtx {
                value_len: children.len(),
                ..ctx.clone()
            };
            replace_list(children, &c);
        }
        Node::PseudoClassSelector {
            name,
            children: Some(ch),
        }
        | Node::PseudoElementSelector {
            name,
            children: Some(ch),
        } => {
            let c = RCtx {
                function: Some(name.clone()),
                ..ctx.clone()
            };
            replace_list(ch, &c);
        }
        Node::AttributeSelector { value: Some(v), .. } => replace_opt(v, ctx),
        Node::MediaFeature { value: Some(v), .. } => replace_opt(v, ctx),
        Node::Ratio { left, right } => {
            replace_opt(left, ctx);
            if let Some(r) = right {
                replace_opt(r, ctx);
            }
        }
        _ => {
            if let Some(c) = node.children_mut() {
                replace_list(c, ctx);
            }
        }
    }
}

/// Returns false when the item at `i` was removed.
fn replace_leave(list: &mut [Node], i: usize, ctx: &RCtx) -> bool {
    let node = &mut list[i];
    match node {
        Node::Atrule { name, block, .. } => {
            if keyword_basename(name) == "keyframes" {
                compress_keyframes(block.as_deref_mut());
            }
        }
        Node::AttributeSelector { value, .. } => {
            if let Some(v) = value
                && let Node::Str(s) = &**v
                && can_unquote(s)
            {
                *value = Some(Box::new(Node::Identifier(s.clone())));
            }
        }
        Node::Value(children) => {
            if let Some(p) = &ctx.declaration {
                match property(p).basename.as_str() {
                    "font" => compress_font(children),
                    "font-weight" => compress_font_weight(children),
                    "background" => compress_background(children),
                    "border" | "outline" => compress_border(children),
                    _ => {}
                }
            }
        }
        Node::Dimension { value, unit } => {
            let v = pack_number(value);
            *value = v.clone();
            if v == "0"
                && !ctx.atrule_prelude
                && let Some(p) = &ctx.declaration
            {
                let u = unit.to_lowercase();
                let length = [
                    "px", "mm", "cm", "in", "pt", "pc", "em", "ex", "ch", "rem", "vh", "vw",
                    "vmin", "vmax", "vm",
                ]
                .contains(&u.as_str());
                if length
                    && p != "-ms-flex"
                    && p != "flex"
                    && !ctx
                        .function
                        .as_deref()
                        .is_some_and(|f| matches!(f, "calc" | "min" | "max" | "clamp"))
                {
                    *node = Node::Number(v);
                }
            }
        }
        Node::Percentage(value) => {
            let v = pack_number(value);
            *value = v.clone();
            if let Some(p) = &ctx.declaration {
                let black = [
                    "width",
                    "min-width",
                    "max-width",
                    "height",
                    "min-height",
                    "max-height",
                    "flex",
                    "-ms-flex",
                ];
                if v == "0"
                    && !black.contains(&p.as_str())
                    && ZERO_PERCENT_IS_LENGTH.contains(&p.to_lowercase().as_str())
                {
                    *node = Node::Number(v);
                }
            }
        }
        Node::Number(value) => *value = pack_number(value),
        Node::Url(value) => *value = value.replace('\\', "/"),
        Node::Hash(_) => compress_hex(node),
        Node::Identifier(name) => {
            if let Some(p) = &ctx.declaration {
                let color = name.to_lowercase();
                if let Some(hex) = NAME_TO_HEX
                    .iter()
                    .find(|(n, _)| *n == color)
                    .map(|(_, h)| *h)
                    && ident_is_color(ctx, p)
                {
                    if hex.len() < color.len() {
                        *node = Node::Hash(hex.to_string());
                    } else {
                        *name = if color == "grey" {
                            "gray".into()
                        } else {
                            color
                        };
                    }
                }
            }
        }
        Node::Function { .. } => compress_function(node, ctx),
        _ => {}
    }
    true
}

/// csso replace/atrule/keyframes.js, including where it throws on
/// unexpected block content (svgo then fails).
fn compress_keyframes(block: Option<&mut Node>) {
    let Some(block) = block else {
        crate::crash("Cannot read properties of null (reading 'children')");
        return;
    };
    for rule in block.children_mut().into_iter().flatten() {
        let prelude = match rule {
            Node::Rule { prelude, .. } => &mut **prelude,
            Node::Atrule {
                prelude: Some(p), ..
            } => &mut **p,
            _ => {
                crate::crash("Cannot read properties of undefined (reading 'children')");
                return;
            }
        };
        let Some(sels) = prelude.children_mut() else {
            crate::crash("Cannot read properties of undefined (reading 'forEach')");
            return;
        };
        for sel in sels {
            let Some(items) = sel.children_mut() else {
                crate::crash("Cannot read properties of undefined (reading 'forEach')");
                return;
            };
            for d in items {
                match d {
                    Node::Percentage(v) if v == "100" => *d = Node::TypeSelector("to".into()),
                    Node::TypeSelector(n) if n == "from" => *d = Node::Percentage("0".into()),
                    _ => {}
                }
            }
        }
    }
}

fn can_unquote(v: &str) -> bool {
    if v.is_empty() || v == "-" {
        return false;
    }
    let b = v.as_bytes();
    let starts_bad = (b[0] == b'-' && b.get(1).is_some_and(u8::is_ascii_digit))
        || b[0].is_ascii_digit()
        || v.starts_with("--");
    if starts_bad {
        return false;
    }
    !v.chars().any(|c| {
        let c = c as u32;
        c <= 0x2c
            || c == 0x2e
            || c == 0x2f
            || (0x3a..=0x40).contains(&c)
            || (0x5b..=0x5e).contains(&c)
            || c == 0x60
            || (0x7b..=0x9f).contains(&c)
    })
}

fn compress_hex(node: &mut Node) {
    let Node::Hash(v) = node else { return };
    let mut color = v.to_lowercase();
    let b = color.as_bytes();
    if b.len() == 6 && b[0] == b[1] && b[2] == b[3] && b[4] == b[5] {
        color = format!("{}{}{}", b[0] as char, b[2] as char, b[4] as char);
    }
    match HEX_TO_NAME.iter().find(|(h, _)| *h == color) {
        Some((_, name)) => *node = Node::Identifier(name.to_string()),
        None => *v = color,
    }
}

fn compress_font(list: &mut Vec<Node>) {
    let mut i = list.len();
    while i > 0 {
        i -= 1;
        if i >= list.len() {
            continue;
        }
        match &list[i] {
            Node::Identifier(n) if n == "bold" => list[i] = Node::Number("700".into()),
            Node::Identifier(n) if n == "normal" => {
                if i > 0 && matches!(&list[i - 1], Node::Operator(o) if o == "/") {
                    list.remove(i - 1);
                    i -= 1;
                }
                list.remove(i);
            }
            _ => {}
        }
    }
    if list.is_empty() {
        list.push(Node::Identifier("normal".into()));
    }
}

fn compress_font_weight(list: &mut [Node]) {
    if let Some(first) = list.first_mut() {
        match first {
            Node::Identifier(n) if n == "normal" => *first = Node::Number("400".into()),
            Node::Identifier(n) if n == "bold" => *first = Node::Number("700".into()),
            _ => {}
        }
    }
}

fn compress_background(list: &mut Vec<Node>) {
    let mut new_value = Vec::new();
    let mut buffer: Vec<Node> = Vec::new();
    let flush = |new_value: &mut Vec<Node>, buffer: &mut Vec<Node>| {
        if buffer.is_empty() {
            buffer.push(Node::Number("0".into()));
            buffer.push(Node::Number("0".into()));
        }
        new_value.append(buffer);
    };
    for n in list.drain(..) {
        if matches!(&n, Node::Operator(v) if v == ",") {
            flush(&mut new_value, &mut buffer);
            new_value.push(n);
            continue;
        }
        if matches!(&n, Node::Identifier(v) if matches!(v.as_str(), "transparent" | "none" | "repeat" | "scroll"))
        {
            continue;
        }
        buffer.push(n);
    }
    flush(&mut new_value, &mut buffer);
    *list = new_value;
}

fn compress_border(list: &mut Vec<Node>) {
    let mut i = 0;
    while i < list.len() {
        if matches!(&list[i], Node::Identifier(n) if n.to_lowercase() == "none") {
            if list.len() == 1 {
                list[i] = Node::Number("0".into());
            } else {
                list.remove(i);
                continue;
            }
        }
        i += 1;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ArgT {
    Number,
    Percentage,
    Alpha,
    Angle,
}

fn parse_function_args(children: &[Node], count: usize, rgb: bool) -> Option<Vec<f64>> {
    let mut args: Vec<(ArgT, f64)> = Vec::new();
    let mut was_value = false;
    for c in children {
        match c {
            Node::Number(v) | Node::Percentage(v) => {
                if was_value {
                    return None;
                }
                was_value = true;
                let t = if matches!(c, Node::Number(_)) {
                    ArgT::Number
                } else {
                    ArgT::Percentage
                };
                args.push((t, js::to_number(v)));
            }
            Node::Operator(v) => {
                if v == "," {
                    if !was_value {
                        return None;
                    }
                    was_value = false;
                } else if was_value || v != "+" {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if args.len() != count {
        return None;
    }
    if args.len() == 4 {
        if args[3].0 != ArgT::Number {
            return None;
        }
        args[3].0 = ArgT::Alpha;
    }
    if rgb {
        if args[0].0 != args[1].0 || args[0].0 != args[2].0 {
            return None;
        }
    } else {
        if args[0].0 != ArgT::Number
            || args[1].0 != ArgT::Percentage
            || args[2].0 != ArgT::Percentage
        {
            return None;
        }
        args[0].0 = ArgT::Angle;
    }
    Some(
        args.into_iter()
            .map(|(t, v)| {
                let mut value = js_max(0.0, v);
                match t {
                    ArgT::Number => value = js_min(value, 255.0),
                    ArgT::Percentage => {
                        value = js_min(value, 100.0) / 100.0;
                        if !rgb {
                            return value;
                        }
                        value *= 255.0;
                    }
                    ArgT::Angle => return (((value % 360.0) + 360.0) % 360.0) / 360.0,
                    ArgT::Alpha => return js_min(value, 1.0),
                }
                js::round(value)
            })
            .collect(),
    )
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn hue_to_rgb(p: f64, q: f64, mut t: f64) -> f64 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 1.0 / 2.0 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

fn hsl_to_rgb(a: &[f64]) -> Vec<f64> {
    let (h, s, l) = (a[0], a[1], a[2]);
    let (r, g, b);
    if s == 0.0 {
        r = l;
        g = l;
        b = l;
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        r = hue_to_rgb(p, q, h + 1.0 / 3.0);
        g = hue_to_rgb(p, q, h);
        b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    }
    vec![
        js::round(r * 255.0),
        js::round(g * 255.0),
        js::round(b * 255.0),
        a.get(3).copied().unwrap_or(f64::NAN),
    ]
}

fn to_hex(v: f64) -> String {
    let s = if v.fract() == 0.0 && v >= 0.0 {
        format!("{:x}", v as u64)
    } else {
        js::num_to_string(v)
    };
    if s.len() == 1 { format!("0{}", s) } else { s }
}

fn compress_function(node: &mut Node, ctx: &RCtx) {
    let Node::Function { name, children } = node else {
        return;
    };
    let mut fname = name.clone();
    let mut args: Option<Vec<f64>> = None;
    if fname == "rgba" || fname == "hsla" {
        let Some(mut a) = parse_function_args(children, 4, fname == "rgba") else {
            return;
        };
        if fname == "hsla" {
            a = hsl_to_rgb(&a);
            *name = "rgba".into();
        }
        if a[3] == 0.0 {
            let scope = ctx.function.as_deref().unwrap_or("");
            let sl = scope.to_lowercase();
            let gradient_scope =
                matches!(sl.as_str(), "to" | "from" | "color-stop") || sl.ends_with("gradient");
            if (a[0] == 0.0 && a[1] == 0.0 && a[2] == 0.0)
                || !gradient_scope
                || ctx.function.is_none()
            {
                *node = Node::Identifier("transparent".into());
                return;
            }
        }
        if a[3] != 1.0 {
            let mut q = a.into_iter();
            children.retain(|c| !matches!(c, Node::Operator(v) if v != ","));
            for c in children.iter_mut() {
                if matches!(c, Node::Operator(_)) {
                    continue;
                }
                let v = q
                    .next()
                    .map_or("NaN".to_string(), |x| pack_number(&js::num_to_string(x)));
                *c = Node::Number(v);
            }
            return;
        }
        args = Some(a);
        fname = "rgb".into();
    }
    if fname == "hsl" {
        let a = match args.take() {
            Some(a) => a,
            None => match parse_function_args(children, 3, false) {
                Some(a) => a,
                None => return,
            },
        };
        args = Some(hsl_to_rgb(&a));
        fname = "rgb".into();
    }
    if fname == "rgb" {
        let a = match args {
            Some(a) => a,
            None => match parse_function_args(children, 3, true) {
                Some(a) => a,
                None => return,
            },
        };
        *node = Node::Hash(format!("{}{}{}", to_hex(a[0]), to_hex(a[1]), to_hex(a[2])));
        compress_hex(node);
    }
}

// ---------------------------------------------------------------- restructure

type ItemId = usize;
/// ruleId -> shorthand key -> TRBL index (restructShorthand)
type ShortsByRule = HashMap<String, HashMap<String, usize>>;
/// fingerprint -> (block list, item) (restructBlock)
type PropsMap = HashMap<String, (ListId, ItemId)>;
type ListId = usize;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Data {
    Rule(usize),
    Atrule(usize),
    Decl(usize),
    Sel(usize),
    Other(usize),
}

struct LItem {
    prev: Option<ItemId>,
    next: Option<ItemId>,
    data: Data,
}

#[derive(Default)]
struct LHdr {
    head: Option<ItemId>,
    tail: Option<ItemId>,
    cursors: Vec<(Option<ItemId>, Option<ItemId>)>,
}

struct RuleObj {
    prelude: ListId,
    block: usize,
    pseudo: Option<String>,
}

struct BlockObj {
    list: ListId,
    avoid_rules_merge: bool,
    is_decl_list: bool,
}

struct AtruleObj {
    name: String,
    prelude: Option<Node>,
    prelude_id: Option<String>,
    block: Option<usize>,
}

#[derive(Clone)]
struct DeclObj {
    important: Important,
    property: String,
    value: Node,
    id: usize,
    length: usize,
    fingerprint: Option<String>,
}

struct SelObj {
    node: Node,
    id: String,
    compare_marker: String,
}

struct Restructure {
    items: Vec<LItem>,
    lists: Vec<LHdr>,
    rules: Vec<RuleObj>,
    blocks: Vec<BlockObj>,
    atrules: Vec<AtruleObj>,
    decls: Vec<DeclObj>,
    sels: Vec<SelObj>,
    others: Vec<Node>,
    root: usize,
    decl_ids: HashMap<String, usize>,
    fingerprint_id: usize,
    /// the wrapped block for minifyBlock
    wrapped: Option<usize>,
}

#[derive(Clone, Copy)]
struct WCtx {
    block: Option<usize>,
    stylesheet: usize,
}

impl Restructure {
    // ---- list primitives (css-tree List semantics incl. cursors)

    fn new_list(&mut self) -> ListId {
        self.lists.push(LHdr::default());
        self.lists.len() - 1
    }

    fn create_item(&mut self, data: Data) -> ItemId {
        self.items.push(LItem {
            prev: None,
            next: None,
            data,
        });
        self.items.len() - 1
    }

    fn update_cursors(
        &mut self,
        l: ListId,
        prev_old: Option<ItemId>,
        prev_new: Option<ItemId>,
        next_old: Option<ItemId>,
        next_new: Option<ItemId>,
    ) {
        for c in self.lists[l].cursors.iter_mut() {
            if c.0 == prev_old {
                c.0 = prev_new;
            }
            if c.1 == next_old {
                c.1 = next_new;
            }
        }
    }

    fn update_cursors_prev_only(
        &mut self,
        l: ListId,
        prev_old: Option<ItemId>,
        prev_new: Option<ItemId>,
    ) {
        for c in self.lists[l].cursors.iter_mut() {
            if c.0 == prev_old {
                c.0 = prev_new;
            }
        }
    }

    fn insert(&mut self, l: ListId, item: ItemId, before: Option<ItemId>) {
        match before {
            Some(b) => {
                let bp = self.items[b].prev;
                self.update_cursors(l, bp, Some(item), Some(b), Some(item));
                match bp {
                    None => {
                        self.lists[l].head = Some(item);
                        self.items[b].prev = Some(item);
                        self.items[item].next = Some(b);
                        self.items[item].prev = None;
                        self.update_cursors_prev_only(l, None, Some(item));
                    }
                    Some(p) => {
                        self.items[p].next = Some(item);
                        self.items[item].prev = Some(p);
                        self.items[b].prev = Some(item);
                        self.items[item].next = Some(b);
                    }
                }
            }
            None => {
                let tail = self.lists[l].tail;
                self.update_cursors(l, tail, Some(item), None, Some(item));
                match tail {
                    Some(t) => {
                        self.items[t].next = Some(item);
                        self.items[item].prev = Some(t);
                    }
                    None => {
                        self.lists[l].head = Some(item);
                        self.items[item].prev = None;
                    }
                }
                self.items[item].next = None;
                self.lists[l].tail = Some(item);
            }
        }
    }

    fn append_data(&mut self, l: ListId, d: Data) {
        let it = self.create_item(d);
        self.insert(l, it, None);
    }

    fn remove(&mut self, l: ListId, item: ItemId) {
        let (p, n) = (self.items[item].prev, self.items[item].next);
        self.update_cursors(l, Some(item), p, Some(item), n);
        match p {
            Some(p) => self.items[p].next = n,
            None => self.lists[l].head = n,
        }
        match n {
            Some(n) => self.items[n].prev = p,
            None => self.lists[l].tail = p,
        }
        self.items[item].prev = None;
        self.items[item].next = None;
    }

    fn insert_list(&mut self, l: ListId, src: ListId, before: Option<ItemId>) {
        let (sh, st) = (self.lists[src].head, self.lists[src].tail);
        let (Some(sh), Some(st)) = (sh, st) else {
            return;
        };
        match before {
            Some(b) => {
                let bp = self.items[b].prev;
                self.update_cursors(l, bp, Some(st), Some(b), Some(sh));
                match bp {
                    Some(p) => {
                        self.items[p].next = Some(sh);
                        self.items[sh].prev = Some(p);
                    }
                    None => self.lists[l].head = Some(sh),
                }
                self.items[b].prev = Some(st);
                self.items[st].next = Some(b);
            }
            None => {
                let tail = self.lists[l].tail;
                self.update_cursors(l, tail, Some(st), None, Some(sh));
                match tail {
                    Some(t) => {
                        self.items[t].next = Some(sh);
                        self.items[sh].prev = Some(t);
                    }
                    None => self.lists[l].head = Some(sh),
                }
                self.lists[l].tail = Some(st);
            }
        }
        self.lists[src].head = None;
        self.lists[src].tail = None;
    }

    fn set_list(&mut self, l: ListId, data: &[Data]) {
        let mut cursor: Option<ItemId> = None;
        self.lists[l].head = None;
        for &d in data {
            let it = self.create_item(d);
            match cursor {
                Some(c) => self.items[c].next = Some(it),
                None => self.lists[l].head = Some(it),
            }
            self.items[it].prev = cursor;
            cursor = Some(it);
        }
        if let Some(c) = cursor {
            self.items[c].next = None;
        }
        self.lists[l].tail = cursor;
    }

    fn copy_list(&mut self, l: ListId) -> ListId {
        let data = self.list_data(l);
        let n = self.new_list();
        for d in data {
            self.append_data(n, d);
        }
        n
    }

    fn list_data(&self, l: ListId) -> Vec<Data> {
        let mut out = Vec::new();
        let mut c = self.lists[l].head;
        while let Some(i) = c {
            out.push(self.items[i].data);
            c = self.items[i].next;
        }
        out
    }

    fn is_empty(&self, l: ListId) -> bool {
        self.lists[l].head.is_none()
    }

    fn alloc_cursor(&mut self, l: ListId, prev: Option<ItemId>, next: Option<ItemId>) -> usize {
        self.lists[l].cursors.push((prev, next));
        self.lists[l].cursors.len() - 1
    }

    fn release_cursor(&mut self, l: ListId) {
        self.lists[l].cursors.pop();
    }

    /// `list.prevUntil(start, fn)` / `nextUntil`.
    fn until(
        &mut self,
        l: ListId,
        start: Option<ItemId>,
        reverse: bool,
        f: &mut dyn FnMut(&mut Self, ItemId) -> bool,
    ) {
        let Some(start) = start else { return };
        let ci = if reverse {
            self.alloc_cursor(l, Some(start), None)
        } else {
            self.alloc_cursor(l, None, Some(start))
        };
        loop {
            let c = self.lists[l].cursors[ci];
            let item = if reverse { c.0 } else { c.1 };
            let Some(item) = item else { break };
            if reverse {
                self.lists[l].cursors[ci].0 = self.items[item].prev;
            } else {
                self.lists[l].cursors[ci].1 = self.items[item].next;
            }
            if f(self, item) {
                break;
            }
        }
        self.release_cursor(l);
    }

    // ---- conversion

    fn build(nodes: Vec<Node>, wrapped: bool) -> Restructure {
        let mut r = Restructure {
            items: vec![],
            lists: vec![],
            rules: vec![],
            blocks: vec![],
            atrules: vec![],
            decls: vec![],
            sels: vec![],
            others: vec![],
            root: 0,
            decl_ids: HashMap::new(),
            fingerprint_id: 1,
            wrapped: None,
        };
        let l = r.new_list();
        r.blocks.push(BlockObj {
            list: l,
            avoid_rules_merge: false,
            is_decl_list: false,
        });
        r.root = 0;
        for n in nodes {
            let d = r.convert(n, wrapped);
            r.append_data(l, d);
        }
        r
    }

    fn convert(&mut self, n: Node, wrapped: bool) -> Data {
        match n {
            Node::Rule { prelude, block } => {
                let pl = self.new_list();
                if let Node::SelectorList(sels) = *prelude {
                    for s in sels {
                        self.sels.push(SelObj {
                            node: s,
                            id: String::new(),
                            compare_marker: String::new(),
                        });
                        let id = self.sels.len() - 1;
                        self.append_data(pl, Data::Sel(id));
                    }
                }
                let is_decl_list = matches!(*block, Node::DeclarationList(_));
                let b = self.convert_block(*block, is_decl_list);
                if wrapped && is_decl_list {
                    self.wrapped = Some(b);
                }
                self.rules.push(RuleObj {
                    prelude: pl,
                    block: b,
                    pseudo: None,
                });
                Data::Rule(self.rules.len() - 1)
            }
            Node::Atrule {
                name,
                prelude,
                block,
            } => {
                let block = block.map(|b| self.convert_block(*b, false));
                self.atrules.push(AtruleObj {
                    name,
                    prelude: prelude.map(|p| *p),
                    prelude_id: None,
                    block,
                });
                Data::Atrule(self.atrules.len() - 1)
            }
            Node::Declaration {
                important,
                property,
                value,
            } => {
                self.decls.push(DeclObj {
                    important,
                    property,
                    value: *value,
                    id: 0,
                    length: 0,
                    fingerprint: None,
                });
                Data::Decl(self.decls.len() - 1)
            }
            other => {
                self.others.push(other);
                Data::Other(self.others.len() - 1)
            }
        }
    }

    fn convert_block(&mut self, n: Node, is_decl_list: bool) -> usize {
        let l = self.new_list();
        let children = match n {
            Node::Block(c) | Node::DeclarationList(c) => c,
            _ => vec![],
        };
        for c in children {
            let d = self.convert(c, false);
            self.append_data(l, d);
        }
        self.blocks.push(BlockObj {
            list: l,
            avoid_rules_merge: false,
            is_decl_list,
        });
        self.blocks.len() - 1
    }

    fn to_node(&self, d: Data) -> Node {
        match d {
            Data::Rule(r) => {
                let rule = &self.rules[r];
                let sels = self
                    .list_data(rule.prelude)
                    .into_iter()
                    .map(|d| self.to_node(d))
                    .collect();
                Node::Rule {
                    prelude: Box::new(Node::SelectorList(sels)),
                    block: Box::new(self.block_node(rule.block)),
                }
            }
            Data::Atrule(a) => {
                let at = &self.atrules[a];
                Node::Atrule {
                    name: at.name.clone(),
                    prelude: at.prelude.clone().map(Box::new),
                    block: at.block.map(|b| Box::new(self.block_node(b))),
                }
            }
            Data::Decl(i) => {
                let d = &self.decls[i];
                Node::Declaration {
                    important: d.important.clone(),
                    property: d.property.clone(),
                    value: Box::new(d.value.clone()),
                }
            }
            Data::Sel(i) => self.sels[i].node.clone(),
            Data::Other(i) => self.others[i].clone(),
        }
    }

    fn block_node(&self, b: usize) -> Node {
        let children: Vec<Node> = self
            .list_data(self.blocks[b].list)
            .into_iter()
            .map(|d| self.to_node(d))
            .collect();
        if self.blocks[b].is_decl_list {
            Node::DeclarationList(children)
        } else {
            Node::Block(children)
        }
    }

    fn into_nodes(self) -> (Vec<Node>, Option<Node>) {
        let nodes = self
            .list_data(self.blocks[self.root].list)
            .into_iter()
            .map(|d| self.to_node(d))
            .collect();
        let block = self.wrapped.map(|b| self.block_node(b));
        (nodes, block)
    }

    // ---- walker (visit: Rule / Atrule fast traversal)

    fn walk(
        &mut self,
        visit_atrule: bool,
        reverse: bool,
        f: &mut dyn FnMut(&mut Self, Data, ItemId, ListId, WCtx),
    ) {
        let root = self.root;
        let ctx = WCtx {
            block: None,
            stylesheet: root,
        };
        let l = self.blocks[root].list;
        self.walk_list(l, reverse, visit_atrule, ctx, f);
    }

    fn walk_list(
        &mut self,
        l: ListId,
        reverse: bool,
        visit_atrule: bool,
        ctx: WCtx,
        f: &mut dyn FnMut(&mut Self, Data, ItemId, ListId, WCtx),
    ) {
        let ci = if reverse {
            self.alloc_cursor(l, self.lists[l].tail, None)
        } else {
            self.alloc_cursor(l, None, self.lists[l].head)
        };
        loop {
            let c = self.lists[l].cursors[ci];
            let item = if reverse { c.0 } else { c.1 };
            let Some(item) = item else { break };
            if reverse {
                self.lists[l].cursors[ci].0 = self.items[item].prev;
            } else {
                self.lists[l].cursors[ci].1 = self.items[item].next;
            }
            let data = self.items[item].data;
            match data {
                Data::Rule(r) => {
                    if !visit_atrule {
                        f(self, data, item, l, ctx);
                    }
                    let b = self.rules[r].block;
                    let bl = self.blocks[b].list;
                    let inner = WCtx {
                        block: if self.blocks[b].is_decl_list {
                            ctx.block
                        } else {
                            Some(b)
                        },
                        ..ctx
                    };
                    self.walk_list(bl, reverse, visit_atrule, inner, f);
                }
                Data::Atrule(a) => {
                    if visit_atrule {
                        f(self, data, item, l, ctx);
                    }
                    if let Some(b) = self.atrules[a].block {
                        let bl = self.blocks[b].list;
                        self.walk_list(
                            bl,
                            reverse,
                            visit_atrule,
                            WCtx {
                                block: Some(b),
                                ..ctx
                            },
                            f,
                        );
                    }
                }
                _ => {}
            }
        }
        self.release_cursor(l);
    }

    // ---- prepare

    fn mark_declaration(&mut self, d: usize) {
        let node = self.to_node(Data::Decl(d));
        let s = css_gen(&node);
        let next = self.decl_ids.len() + 1;
        let id = *self.decl_ids.entry(s.clone()).or_insert(next);
        let o = &mut self.decls[d];
        o.id = id;
        o.length = s.encode_utf16().count();
        o.fingerprint = None;
    }

    fn prepare(&mut self) -> Result<(), String> {
        let mut err = None;
        self.walk(false, false, &mut |r, d, _item, _l, _ctx| {
            let Data::Rule(ri) = d else { return };
            let bl = r.blocks[r.rules[ri].block].list;
            for dd in r.list_data(bl) {
                match dd {
                    Data::Decl(x) => r.mark_declaration(x),
                    _ => err = Some("csso: non-declaration in block".to_string()),
                }
            }
            r.process_selector(ri);
        });
        if let Some(e) = err {
            return Err(e);
        }
        self.walk(true, false, &mut |r, d, _item, _l, _ctx| {
            let Data::Atrule(ai) = d else { return };
            if let Some(p) = &r.atrules[ai].prelude {
                r.atrules[ai].prelude_id = Some(css_gen(p));
            }
            if keyword_basename(&r.atrules[ai].name) == "keyframes"
                && let Some(b) = r.atrules[ai].block
            {
                r.blocks[b].avoid_rules_merge = true;
                let bl = r.blocks[b].list;
                for dd in r.list_data(bl) {
                    if let Data::Rule(rr) = dd {
                        for s in r.list_data(r.rules[rr].prelude) {
                            if let Data::Sel(si) = s {
                                r.sels[si].compare_marker = r.sels[si].id.clone();
                            }
                        }
                    }
                }
            }
        });
        Ok(())
    }

    fn process_selector(&mut self, ri: usize) {
        let mut pseudos: Vec<String> = Vec::new();
        for d in self.list_data(self.rules[ri].prelude) {
            let Data::Sel(si) = d else { continue };
            let mut tag = "*".to_string();
            for n in self.sels[si]
                .node
                .children()
                .map(|c| c.as_slice())
                .unwrap_or(&[])
            {
                match n {
                    Node::PseudoClassSelector { name, .. } => {
                        let l = name.to_lowercase();
                        if !matches!(
                            l.as_str(),
                            "link"
                                | "visited"
                                | "hover"
                                | "active"
                                | "first-letter"
                                | "first-line"
                                | "after"
                                | "before"
                        ) {
                            let p = format!(":{}", l);
                            if !pseudos.contains(&p) {
                                pseudos.push(p);
                            }
                        }
                    }
                    Node::PseudoElementSelector { name, .. } => {
                        let l = name.to_lowercase();
                        if !matches!(
                            l.as_str(),
                            "first-letter" | "first-line" | "after" | "before"
                        ) {
                            let p = format!("::{}", l);
                            if !pseudos.contains(&p) {
                                pseudos.push(p);
                            }
                        }
                    }
                    Node::TypeSelector(name) => tag = name.to_lowercase(),
                    Node::AttributeSelector { flags: Some(f), .. } => {
                        let p = format!("[{}]", f.to_lowercase());
                        if !pseudos.contains(&p) {
                            pseudos.push(p);
                        }
                    }
                    Node::Combinator(_) => tag = "*".into(),
                    _ => {}
                }
            }
            let sp = crate::style::specificity(&self.sels[si].node);
            let mut marker = format!("{},{},{}", sp[0], sp[1], sp[2]);
            if tag != "*" {
                marker.push(',');
                marker.push_str(&tag);
            }
            self.sels[si].compare_marker = marker;
            self.sels[si].id = css_gen(&self.sels[si].node);
        }
        self.rules[ri].pseudo = if pseudos.is_empty() {
            None
        } else {
            let mut p = pseudos;
            p.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            Some(p.join(","))
        };
    }

    // ---- utils

    fn data_id(&self, d: Data) -> Option<String> {
        match d {
            Data::Sel(s) => Some(self.sels[s].id.clone()),
            Data::Decl(x) => Some(self.decls[x].id.to_string()),
            _ => None,
        }
    }

    fn is_equal_lists(&self, a: ListId, b: ListId) -> bool {
        let (da, db) = (self.list_data(a), self.list_data(b));
        let mut i = 0;
        while i < da.len() && i < db.len() && self.data_id(da[i]) == self.data_id(db[i]) {
            i += 1;
        }
        i == da.len() && i == db.len()
    }

    fn add_selectors(&mut self, dest: ListId, source: ListId) {
        for sd in self.list_data(source) {
            let Data::Sel(si) = sd else { continue };
            let new_str = self.sels[si].id.clone();
            let mut cursor = self.lists[dest].head;
            let mut dup = false;
            while let Some(c) = cursor {
                let Data::Sel(ci) = self.items[c].data else {
                    break;
                };
                let next_str = &self.sels[ci].id;
                if *next_str == new_str {
                    dup = true;
                    break;
                }
                if js_gt(next_str, &new_str) {
                    break;
                }
                cursor = self.items[c].next;
            }
            if dup {
                continue;
            }
            let it = self.create_item(sd);
            self.insert(dest, it, cursor);
        }
    }

    fn markers(&self, l: ListId) -> Vec<String> {
        self.list_data(l)
            .iter()
            .map(|d| {
                if let Data::Sel(s) = d {
                    self.sels[*s].compare_marker.clone()
                } else {
                    String::new()
                }
            })
            .collect()
    }

    fn has_similar_selectors(&self, a: ListId, b: ListId) -> bool {
        let mb = self.markers(b);
        self.markers(a).iter().any(|m| mb.contains(m))
    }

    /// `unsafeToSkipNode.call(selectors, node)`
    fn unsafe_to_skip(&self, d: Data, selectors: ListId) -> bool {
        match d {
            Data::Rule(r) => self.has_similar_selectors(self.rules[r].prelude, selectors),
            Data::Atrule(a) => match self.atrules[a].block {
                Some(b) => self
                    .list_data(self.blocks[b].list)
                    .into_iter()
                    .any(|x| self.unsafe_to_skip(x, selectors)),
                None => true,
            },
            Data::Decl(_) => false,
            _ => true,
        }
    }

    // ---- steps

    fn run(&mut self, force_media_merge: bool) -> Result<(), String> {
        self.prepare()?;
        self.merge_atrule(force_media_merge);
        self.initial_merge_ruleset();
        self.disjoin_ruleset();
        self.restruct_shorthand();
        self.restruct_block()?;
        self.merge_ruleset();
        self.restruct_ruleset();
        Ok(())
    }

    fn merge_atrule(&mut self, force_media_merge: bool) {
        // relocateAtrules
        let root_list = self.blocks[self.root].list;
        let mut collected: Vec<(String, Vec<(String, ListId)>)> = Vec::new();
        let mut top: Option<ItemId> = None;
        let ci = self.alloc_cursor(root_list, None, self.lists[root_list].head);
        while let Some(item) = self.lists[root_list].cursors[ci].1 {
            self.lists[root_list].cursors[ci].1 = self.items[item].next;
            match self.items[item].data {
                Data::Atrule(a) => {
                    let name = keyword_basename(&self.atrules[a].name);
                    let single = match name.as_str() {
                        "keyframes" => Some(true),
                        "media" if force_media_merge => Some(false),
                        _ => None,
                    };
                    if let Some(single) = single {
                        let id = format!(
                            "{}/{}",
                            self.atrules[a].name.to_lowercase(),
                            self.atrules[a]
                                .prelude_id
                                .clone()
                                .unwrap_or_else(|| "null".into())
                        );
                        let gi = match collected.iter().position(|(n, _)| *n == name) {
                            Some(i) => i,
                            None => {
                                collected.push((name.clone(), vec![]));
                                collected.len() - 1
                            }
                        };
                        if single {
                            collected[gi].1.retain(|(k, _)| *k != id);
                        }
                        let li = match collected[gi].1.iter().position(|(k, _)| *k == id) {
                            Some(i) => collected[gi].1[i].1,
                            None => {
                                let nl = self.new_list();
                                collected[gi].1.push((id, nl));
                                nl
                            }
                        };
                        self.remove(root_list, item);
                        self.insert(li, item, None);
                        continue;
                    }
                    if top.is_none() && name != "charset" && name != "import" {
                        top = Some(item);
                    }
                }
                _ => {
                    if top.is_none() {
                        top = Some(item);
                    }
                }
            }
        }
        self.release_cursor(root_list);
        for (name, ids) in collected {
            for (_, l) in ids {
                self.insert_list(root_list, l, if name == "media" { None } else { top });
            }
        }
        // merge adjacent @media with the same prelude (reverse walk)
        self.walk(true, true, &mut |r, d, item, l, _ctx| {
            let Data::Atrule(a) = d else { return };
            if r.atrules[a].name != "media" {
                return;
            }
            let Some(p) = r.items[item].prev else { return };
            let Data::Atrule(pa) = r.items[p].data else {
                return;
            };
            if r.atrules[pa].name != "media" {
                return;
            }
            if r.atrules[a].prelude.is_some()
                && r.atrules[pa].prelude.is_some()
                && r.atrules[a].prelude_id == r.atrules[pa].prelude_id
            {
                if let (Some(pb), Some(nb)) = (r.atrules[pa].block, r.atrules[a].block) {
                    let (pl, nl) = (r.blocks[pb].list, r.blocks[nb].list);
                    r.insert_list(pl, nl, None);
                }
                r.remove(l, item);
            }
        });
    }

    fn initial_merge_ruleset(&mut self) {
        self.walk(false, false, &mut |r, d, item, l, _ctx| {
            let Data::Rule(ri) = d else { return };
            let selectors = r.rules[ri].prelude;
            let decls = r.blocks[r.rules[ri].block].list;
            let start = r.items[item].prev;
            r.until(l, start, true, &mut |r, prev_item| {
                let pd = r.items[prev_item].data;
                let Data::Rule(pr) = pd else {
                    return r.unsafe_to_skip(pd, selectors);
                };
                let prev_sels = r.rules[pr].prelude;
                let prev_decls = r.blocks[r.rules[pr].block].list;
                if r.rules[ri].pseudo == r.rules[pr].pseudo {
                    if r.is_equal_lists(prev_sels, selectors) {
                        r.insert_list(prev_decls, decls, None);
                        r.remove(l, item);
                        return true;
                    }
                    if r.is_equal_lists(decls, prev_decls) {
                        r.add_selectors(prev_sels, selectors);
                        r.remove(l, item);
                        return true;
                    }
                }
                r.has_similar_selectors(selectors, prev_sels)
            });
        });
    }

    fn disjoin_ruleset(&mut self) {
        self.walk(false, true, &mut |r, d, item, l, _ctx| {
            let Data::Rule(ri) = d else { return };
            let selectors = r.rules[ri].prelude;
            while r.lists[selectors].head != r.lists[selectors].tail {
                let head = r.lists[selectors].head.unwrap();
                let ns = r.new_list();
                r.remove(selectors, head);
                r.insert(ns, head, None);
                let block = r.rules[ri].block;
                let bl = r.copy_list(r.blocks[block].list);
                let is_decl_list = r.blocks[block].is_decl_list;
                r.blocks.push(BlockObj {
                    list: bl,
                    avoid_rules_merge: false,
                    is_decl_list,
                });
                let nb = r.blocks.len() - 1;
                let pseudo = r.rules[ri].pseudo.clone();
                r.rules.push(RuleObj {
                    prelude: ns,
                    block: nb,
                    pseudo,
                });
                let nr = r.rules.len() - 1;
                let it = r.create_item(Data::Rule(nr));
                r.insert(l, it, Some(item));
            }
        });
    }

    fn restruct_shorthand(&mut self) {
        struct Short {
            op: u8,
            block: ListId,
            item: ItemId,
            sh: usize,
        }
        let mut shorts_arena: Vec<Trbl> = Vec::new();
        let mut short_decls: Vec<Short> = Vec::new();
        let mut stylesheet_map: HashMap<usize, (Option<String>, ShortsByRule)> = HashMap::new();
        self.walk(false, true, &mut |r, d, _item, _l, ctx| {
            let Data::Rule(ri) = d else { return };
            let ss = ctx.block.unwrap_or(ctx.stylesheet);
            let first = r.lists[r.rules[ri].prelude].head.map(|h| r.items[h].data);
            let first_id = match first {
                Some(Data::Sel(s)) => r.sels[s].id.clone(),
                _ => String::new(),
            };
            let rule_id = format!(
                "{}|{}",
                r.rules[ri].pseudo.clone().unwrap_or_default(),
                first_id
            );
            let entry = stylesheet_map.entry(ss).or_insert((None, HashMap::new()));
            let mut last_short = entry.0.clone();
            let shorts = entry.1.entry(rule_id).or_default();
            // processRule
            let decls = r.blocks[r.rules[ri].block].list;
            let selector = first_id;
            let ci = r.alloc_cursor(decls, r.lists[decls].tail, None);
            while let Some(it) = r.lists[decls].cursors[ci].0 {
                r.lists[decls].cursors[ci].0 = r.items[it].prev;
                let Data::Decl(di) = r.items[it].data else {
                    continue;
                };
                let prop = r.decls[di].property.clone();
                let Some(key) = main_property(&prop) else {
                    continue;
                };
                let mut op = 1u8;
                let mut sh: Option<usize> = None;
                if (last_short.is_none() || last_short.as_deref() == Some(selector.as_str()))
                    && let Some(&s) = shorts.get(key)
                {
                    op = 2;
                    sh = Some(s);
                }
                let decl = r.decls[di].clone();
                let added = sh.is_some_and(|s| shorts_arena[s].add(&prop, &decl));
                if !added {
                    op = 1;
                    let mut t = Trbl::new(key);
                    if !t.add(&prop, &decl) {
                        last_short = None;
                        continue;
                    }
                    shorts_arena.push(t);
                    sh = Some(shorts_arena.len() - 1);
                }
                shorts.insert(key.to_string(), sh.unwrap());
                short_decls.push(Short {
                    op,
                    block: decls,
                    item: it,
                    sh: sh.unwrap(),
                });
                last_short = Some(selector.clone());
            }
            r.release_cursor(decls);
            stylesheet_map.get_mut(&ss).unwrap().0 = last_short;
        });
        for s in short_decls {
            let t = &shorts_arena[s.sh];
            if !t.is_ok_to_minimize() {
                continue;
            }
            if s.op == 1 {
                let decl = t.get_declaration();
                self.decls.push(decl);
                let nd = self.decls.len() - 1;
                self.mark_declaration(nd);
                self.items[s.item].data = Data::Decl(nd);
            } else {
                self.remove(s.block, s.item);
            }
        }
    }

    fn fingerprint(
        &mut self,
        prop_name: &str,
        d: usize,
        fps: &mut HashMap<usize, String>,
    ) -> String {
        let real = property(prop_name).basename;
        if real == "background" {
            return format!("{}:{}", prop_name, css_gen(&self.decls[d].value));
        }
        let did = self.decls[d].id;
        let fp = match fps.get(&did) {
            Some(f) if !f.is_empty() => f.clone(),
            _ => {
                let f = match &self.decls[d].value {
                    Node::Value(children) => {
                        let mut special: Vec<String> = Vec::new();
                        let mut vendor = String::new();
                        let mut iehack = String::new();
                        let mut raw = false;
                        fingerprint_walk(
                            children,
                            &real,
                            &mut special,
                            &mut vendor,
                            &mut iehack,
                            &mut raw,
                        );
                        if raw {
                            let id = self.fingerprint_id;
                            self.fingerprint_id += 1;
                            format!("!{}", id)
                        } else {
                            special.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                            format!("!{}|{}{}", special.join(","), iehack, vendor)
                        }
                    }
                    Node::Raw(v) => format!("!{}", v),
                    other => css_gen(other),
                };
                fps.insert(did, f.clone());
                f
            }
        };
        format!("{}{}", prop_name, fp)
    }

    fn restruct_block(&mut self) -> Result<(), String> {
        let mut stylesheet_map: HashMap<usize, HashMap<String, PropsMap>> = HashMap::new();
        let mut fps: HashMap<usize, String> = HashMap::new();
        self.walk(false, true, &mut |r, d, item, l, ctx| {
            let Data::Rule(ri) = d else { return };
            let ss = ctx.block.unwrap_or(ctx.stylesheet);
            let first_id = match r.lists[r.rules[ri].prelude].head.map(|h| r.items[h].data) {
                Some(Data::Sel(s)) => r.sels[s].id.clone(),
                _ => String::new(),
            };
            let rule_id = format!("{}|{}", r.rules[ri].pseudo.clone().unwrap_or_default(), first_id);
            let mut props = stylesheet_map.entry(ss).or_default().remove(&rule_id).unwrap_or_default();
            let decls = r.blocks[r.rules[ri].block].list;
            let ci = r.alloc_cursor(decls, r.lists[decls].tail, None);
            while let Some(it) = r.lists[decls].cursors[ci].0 {
                r.lists[decls].cursors[ci].0 = r.items[it].prev;
                let Data::Decl(di) = r.items[it].data else {
                    continue;
                };
                let prop = r.decls[di].property.clone();
                let fp = r.fingerprint(&prop, di, &mut fps);
                let prev = props.get(&fp).copied();
                if let Some((pb, pi)) = prev.filter(|_| prop != "src") {
                    let prev_imp = matches!(r.items[pi].data, Data::Decl(x) if r.decls[x].important != Important::No);
                    if r.decls[di].important != Important::No && !prev_imp {
                        props.insert(fp, (decls, it));
                        r.remove(pb, pi);
                    } else {
                        r.remove(decls, it);
                    }
                } else if r.needless(&props, di, &mut fps) {
                    r.remove(decls, it);
                } else {
                    r.decls[di].fingerprint = Some(fp.clone());
                    props.insert(fp, (decls, it));
                }
            }
            r.release_cursor(decls);
            if r.is_empty(decls) {
                r.remove(l, item);
            }
            stylesheet_map.get_mut(&ss).unwrap().insert(rule_id, props);
        });
        Ok(())
    }

    fn needless(
        &mut self,
        props: &HashMap<String, (ListId, ItemId)>,
        di: usize,
        fps: &mut HashMap<usize, String>,
    ) -> bool {
        let p = property(&self.decls[di].property);
        let Some(table) = needless_table(&p.basename) else {
            return false;
        };
        for entry in table {
            let ppre = self.fingerprint(&format!("{}{}", p.prefix, entry), di, fps);
            if let Some(&(_, pi)) = props.get(&ppre) {
                let prev_imp = matches!(self.items[pi].data, Data::Decl(x) if self.decls[x].important != Important::No);
                if self.decls[di].important == Important::No || prev_imp {
                    return true;
                }
            }
        }
        false
    }

    fn merge_ruleset(&mut self) {
        self.walk(false, false, &mut |r, d, item, l, _ctx| {
            let Data::Rule(ri) = d else { return };
            let selectors = r.rules[ri].prelude;
            let decls = r.blocks[r.rules[ri].block].list;
            let node_marker = match r.lists[selectors].head.map(|h| r.items[h].data) {
                Some(Data::Sel(s)) => r.sels[s].compare_marker.clone(),
                _ => String::new(),
            };
            let mut skipped: HashSet<String> = HashSet::new();
            let start = r.items[item].next;
            r.until(l, start, false, &mut |r, next_item| {
                let nd = r.items[next_item].data;
                let Data::Rule(nr) = nd else {
                    return r.unsafe_to_skip(nd, selectors);
                };
                if r.rules[ri].pseudo != r.rules[nr].pseudo {
                    return true;
                }
                let Some(nfs) = r.lists[r.rules[nr].prelude].head else {
                    return true;
                };
                let Data::Sel(nfs_sel) = r.items[nfs].data else {
                    return true;
                };
                let next_decls = r.blocks[r.rules[nr].block].list;
                let next_marker = r.sels[nfs_sel].compare_marker.clone();
                if skipped.contains(&next_marker) {
                    return true;
                }
                if r.lists[selectors].head == r.lists[selectors].tail {
                    let first = r.lists[selectors].head.map(|h| r.items[h].data);
                    if let Some(Data::Sel(fs)) = first
                        && r.sels[fs].id == r.sels[nfs_sel].id
                    {
                        r.insert_list(decls, next_decls, None);
                        r.remove(l, next_item);
                        return false;
                    }
                }
                if r.is_equal_lists(decls, next_decls) {
                    let next_str = r.sels[nfs_sel].id.clone();
                    let mut c = r.lists[selectors].head;
                    while let Some(ci) = c {
                        let Data::Sel(cs) = r.items[ci].data else {
                            break;
                        };
                        if js_gt(&r.sels[cs].id, &next_str) {
                            r.insert(selectors, nfs, Some(ci));
                            break;
                        }
                        if r.items[ci].next.is_none() {
                            r.insert(selectors, nfs, None);
                            break;
                        }
                        c = r.items[ci].next;
                    }
                    r.remove(l, next_item);
                    return false;
                }
                if next_marker == node_marker {
                    return true;
                }
                skipped.insert(next_marker);
                false
            });
        });
    }

    fn sel_len(&self, l: ListId) -> isize {
        self.list_data(l)
            .iter()
            .map(|d| {
                if let Data::Sel(s) = d {
                    self.sels[*s].id.encode_utf16().count() as isize + 1
                } else {
                    1
                }
            })
            .sum::<isize>()
            - 1
    }

    fn decls_len(&self, ds: &[Data]) -> isize {
        let mut len = 0isize;
        for d in ds {
            if let Data::Decl(x) = d {
                len += self.decls[*x].length as isize;
            }
        }
        len + ds.len() as isize - 1
    }

    /// utils.compareDeclarations
    fn compare_declarations(
        &self,
        l1: ListId,
        l2: ListId,
    ) -> (Vec<Data>, Vec<Data>, Vec<Data>, Vec<Data>) {
        let (mut eq, mut ne1, mut ne2, mut ne2o) = (vec![], vec![], vec![], vec![]);
        let mut fingerprints: HashMap<String, bool> = HashMap::new();
        let mut hash2: HashMap<usize, bool> = HashMap::new();
        let d1 = self.list_data(l1);
        let d2 = self.list_data(l2);
        let decl = |d: &Data| {
            if let Data::Decl(x) = d {
                Some(&self.decls[*x])
            } else {
                None
            }
        };
        for d in &d2 {
            if let Some(x) = decl(d) {
                hash2.insert(x.id, true);
            }
        }
        for d in &d1 {
            let Some(x) = decl(d) else { continue };
            if let Some(f) = &x.fingerprint
                && !f.is_empty()
            {
                fingerprints.insert(f.clone(), x.important != Important::No);
            }
            if hash2.get(&x.id) == Some(&true) {
                hash2.insert(x.id, false);
                eq.push(*d);
            } else {
                ne1.push(*d);
            }
        }
        for d in &d2 {
            let Some(x) = decl(d) else { continue };
            if hash2.get(&x.id) == Some(&true) {
                let fp = x.fingerprint.clone().unwrap_or_else(|| "null".into());
                let imp = x.important != Important::No;
                match fingerprints.get(&fp) {
                    None => ne2.push(*d),
                    Some(&f) if !f && imp => ne2.push(*d),
                    _ => {}
                }
                ne2o.push(*d);
            }
        }
        (eq, ne1, ne2, ne2o)
    }

    fn restruct_ruleset(&mut self) {
        self.walk(false, true, &mut |r, d, item, l, ctx| {
            let Data::Rule(ri) = d else { return };
            let avoid = ctx.block.is_some_and(|b| r.blocks[b].avoid_rules_merge);
            let selectors = r.rules[ri].prelude;
            let block = r.rules[ri].block;
            let mut disallow_down: HashSet<String> = HashSet::new();
            let mut allow_up = true;
            let mut allow_down = true;
            let start = r.items[item].prev;
            r.until(l, start, true, &mut |r, prev_item| {
                let pd = r.items[prev_item].data;
                let Data::Rule(pr) = pd else {
                    let unsafe_ = r.unsafe_to_skip(pd, selectors);
                    if !unsafe_
                        && let Data::Atrule(a) = pd
                        && let Some(b) = r.atrules[a].block
                    {
                        let mut markers = Vec::new();
                        r.collect_rule_markers(r.blocks[b].list, &mut markers);
                        disallow_down.extend(markers);
                    }
                    return unsafe_;
                };
                if r.rules[ri].pseudo != r.rules[pr].pseudo {
                    return true;
                }
                let prev_sels = r.rules[pr].prelude;
                let prev_block = r.rules[pr].block;
                allow_down = !r
                    .markers(prev_sels)
                    .iter()
                    .any(|m| disallow_down.contains(m));
                if !allow_down && !allow_up {
                    return true;
                }
                if allow_up && r.is_equal_lists(prev_sels, selectors) {
                    let (pl, bl) = (r.blocks[prev_block].list, r.blocks[block].list);
                    r.insert_list(pl, bl, None);
                    r.remove(l, item);
                    return true;
                }
                let (eq, ne1, ne2, ne2o) =
                    r.compare_declarations(r.blocks[block].list, r.blocks[prev_block].list);
                if !eq.is_empty() {
                    if ne1.is_empty() && ne2.is_empty() {
                        if allow_down {
                            r.add_selectors(selectors, prev_sels);
                            r.remove(l, prev_item);
                        }
                        return true;
                    } else if !avoid {
                        if !ne1.is_empty() && ne2.is_empty() {
                            let sl = r.sel_len(selectors);
                            let bl = r.decls_len(&eq);
                            if allow_up && sl < bl {
                                r.add_selectors(prev_sels, selectors);
                                let lst = r.blocks[block].list;
                                r.set_list(lst, &ne1);
                            }
                        } else if ne1.is_empty() && !ne2.is_empty() {
                            let sl = r.sel_len(prev_sels);
                            let bl = r.decls_len(&eq);
                            if allow_down && sl < bl {
                                r.add_selectors(selectors, prev_sels);
                                let lst = r.blocks[prev_block].list;
                                r.set_list(lst, &ne2);
                            }
                        } else {
                            let ns = r.copy_list(prev_sels);
                            r.add_selectors(ns, selectors);
                            let new_block_len = r.sel_len(ns) + 2;
                            let bl = r.decls_len(&eq);
                            if bl >= new_block_len {
                                let nbl = r.new_list();
                                r.set_list(nbl, &eq);
                                let is_decl_list = r.blocks[block].is_decl_list;
                                r.blocks.push(BlockObj {
                                    list: nbl,
                                    avoid_rules_merge: false,
                                    is_decl_list,
                                });
                                let nb = r.blocks.len() - 1;
                                let pseudo = r.rules[ri].pseudo.clone();
                                r.rules.push(RuleObj {
                                    prelude: ns,
                                    block: nb,
                                    pseudo,
                                });
                                let nr = r.rules.len() - 1;
                                let new_item = r.create_item(Data::Rule(nr));
                                let lst = r.blocks[block].list;
                                r.set_list(lst, &ne1);
                                let plst = r.blocks[prev_block].list;
                                r.set_list(plst, &ne2o);
                                if allow_up {
                                    r.insert(l, new_item, Some(prev_item));
                                } else {
                                    r.insert(l, new_item, Some(item));
                                }
                                return true;
                            }
                        }
                    }
                }
                if allow_up {
                    let pm = r.markers(prev_sels);
                    let sm = r.markers(selectors);
                    allow_up = !pm.iter().any(|p| sm.contains(p));
                }
                for m in r.markers(prev_sels) {
                    disallow_down.insert(m);
                }
                false
            });
        });
    }

    fn collect_rule_markers(&self, l: ListId, out: &mut Vec<String>) {
        for d in self.list_data(l) {
            match d {
                Data::Rule(r) => {
                    out.extend(self.markers(self.rules[r].prelude));
                    self.collect_rule_markers(self.blocks[self.rules[r].block].list, out);
                }
                Data::Atrule(a) => {
                    if let Some(b) = self.atrules[a].block {
                        self.collect_rule_markers(self.blocks[b].list, out);
                    }
                }
                _ => {}
            }
        }
    }
}

/// JS string `>` comparison (UTF-16 order).
fn js_gt(a: &str, b: &str) -> bool {
    a.encode_utf16().gt(b.encode_utf16())
}

fn fingerprint_walk(
    children: &[Node],
    real: &str,
    special: &mut Vec<String>,
    vendor: &mut String,
    iehack: &mut String,
    raw: &mut bool,
) {
    for node in children {
        match node {
            Node::Value(c) | Node::Brackets(c) | Node::Parentheses(c) => {
                fingerprint_walk(c, real, special, vendor, iehack, raw)
            }
            Node::Raw(_) => *raw = true,
            Node::Identifier(name) => {
                if vendor.is_empty() {
                    *vendor = keyword_vendor(name);
                }
                if let Some(h) = ie_hack(name) {
                    *iehack = h;
                }
                let safe: Option<&[&str]> = match real {
                    "cursor" => Some(&[
                        "auto",
                        "crosshair",
                        "default",
                        "move",
                        "text",
                        "wait",
                        "help",
                        "n-resize",
                        "e-resize",
                        "s-resize",
                        "w-resize",
                        "ne-resize",
                        "nw-resize",
                        "se-resize",
                        "sw-resize",
                        "pointer",
                        "progress",
                        "not-allowed",
                        "no-drop",
                        "vertical-text",
                        "all-scroll",
                        "col-resize",
                        "row-resize",
                    ]),
                    "overflow" => Some(&["hidden", "visible", "scroll", "auto"]),
                    "position" => Some(&["static", "relative", "absolute", "fixed"]),
                    _ => None,
                };
                let add = match safe {
                    Some(s) => !s.contains(&name.as_str()),
                    None => match real {
                        "display" => {
                            let l = name.to_lowercase();
                            ["table", "ruby", "flex", "grid", "contents", "run-in"]
                                .iter()
                                .any(|k| l.contains(k))
                                || l.ends_with("-box")
                                || l.ends_with("-flexbox")
                        }
                        "text-align" => matches!(
                            name.to_lowercase().as_str(),
                            "start" | "end" | "match-parent" | "justify-all"
                        ),
                        _ => false,
                    },
                };
                if add && !special.contains(name) {
                    special.push(name.clone());
                }
            }
            Node::Function { name, children: c } => {
                if vendor.is_empty() {
                    *vendor = keyword_vendor(name);
                }
                let mut n = name.clone();
                if n == "rect" && !c.iter().any(|x| matches!(x, Node::Operator(v) if v == ",")) {
                    n = "rect-backward".into();
                }
                let key = format!("{}()", n);
                if !special.contains(&key) {
                    special.push(key);
                }
                fingerprint_walk(c, real, special, vendor, iehack, raw);
            }
            Node::Dimension { unit, .. } => {
                if let Some(h) = ie_hack(unit) {
                    *iehack = h;
                }
                if matches!(unit.as_str(), "rem" | "vw" | "vh" | "vmin" | "vmax" | "vm")
                    && !special.contains(unit)
                {
                    special.push(unit.clone());
                }
            }
            _ => {}
        }
    }
}

/// `/\\[09]/` match.
fn ie_hack(s: &str) -> Option<String> {
    let i = s.find("\\0").or_else(|| s.find("\\9"))?;
    let a = s.find("\\0");
    let b = s.find("\\9");
    let first = match (a, b) {
        (Some(x), Some(y)) => x.min(y),
        _ => i,
    };
    Some(s[first..first + 2].to_string())
}

fn needless_table(basename: &str) -> Option<&'static [&'static str]> {
    Some(match basename {
        "border-width" | "border-style" | "border-color" | "border-top" | "border-right"
        | "border-bottom" | "border-left" => &["border"],
        "border-top-width" => &["border-top", "border-width", "border"],
        "border-right-width" => &["border-right", "border-width", "border"],
        "border-bottom-width" => &["border-bottom", "border-width", "border"],
        "border-left-width" => &["border-left", "border-width", "border"],
        "border-top-style" => &["border-top", "border-style", "border"],
        "border-right-style" => &["border-right", "border-style", "border"],
        "border-bottom-style" => &["border-bottom", "border-style", "border"],
        "border-left-style" => &["border-left", "border-style", "border"],
        "border-top-color" => &["border-top", "border-color", "border"],
        "border-right-color" => &["border-right", "border-color", "border"],
        "border-bottom-color" => &["border-bottom", "border-color", "border"],
        "border-left-color" => &["border-left", "border-color", "border"],
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => &["margin"],
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => &["padding"],
        "font-style" | "font-variant" | "font-weight" | "font-size" | "font-family" => &["font"],
        "list-style-type" | "list-style-position" | "list-style-image" => &["list-style"],
        _ => return None,
    })
}

fn main_property(p: &str) -> Option<&'static str> {
    Some(match p {
        "margin" | "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => "margin",
        "padding" | "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            "padding"
        }
        "border-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => "border-color",
        "border-width"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => "border-width",
        "border-style"
        | "border-top-style"
        | "border-right-style"
        | "border-bottom-style"
        | "border-left-style" => "border-style",
        _ => return None,
    })
}

fn side_of(p: &str) -> Option<usize> {
    let s = p.rsplit_once('-').map(|(a, b)| {
        if ["color", "width", "style"].contains(&b) {
            a.rsplit_once('-').map_or("", |x| x.1)
        } else {
            b
        }
    })?;
    if !p.starts_with("margin-") && !p.starts_with("padding-") && !p.starts_with("border-") {
        return None;
    }
    ["top", "right", "bottom", "left"]
        .iter()
        .position(|x| *x == s)
}

#[derive(Clone)]
struct SideVal {
    node: Node,
    special: Option<String>,
    important: Important,
}

struct Trbl {
    name: &'static str,
    iehack: Option<String>,
    sides: [Option<SideVal>; 4],
}

impl Trbl {
    fn new(name: &'static str) -> Trbl {
        Trbl {
            name,
            iehack: None,
            sides: [None, None, None, None],
        }
    }

    fn value_sequence(&mut self, d: &DeclObj, count: usize) -> Option<Vec<SideVal>> {
        let Node::Value(children) = &d.value else {
            return None;
        };
        let mut values = Vec::new();
        let mut iehack = String::new();
        for child in children {
            let mut special: Option<String> = None;
            match child {
                Node::Identifier(name) => match name.as_str() {
                    "\\0" | "\\9" => {
                        iehack = name.clone();
                        continue;
                    }
                    "inherit" | "initial" | "unset" | "revert" => special = Some(name.clone()),
                    _ => {}
                },
                Node::Dimension { unit, .. } => {
                    if matches!(unit.as_str(), "rem" | "vw" | "vh" | "vmin" | "vmax" | "vm") {
                        special = Some(unit.clone());
                    }
                }
                Node::Hash(_) | Node::Number(_) | Node::Percentage(_) => {}
                Node::Function { name, .. } => {
                    if name == "var" {
                        return None;
                    }
                    special = Some(name.clone());
                }
                _ => return None,
            }
            values.push(SideVal {
                node: child.clone(),
                special,
                important: d.important.clone(),
            });
        }
        if values.len() > count {
            return None;
        }
        if let Some(h) = &self.iehack
            && *h != iehack
        {
            return None;
        }
        self.iehack = Some(iehack);
        Some(values)
    }

    fn can_override(&self, side: usize, v: &SideVal) -> bool {
        match &self.sides[side] {
            None => true,
            Some(cur) => v.important != Important::No && cur.important == Important::No,
        }
    }

    fn add(&mut self, name: &str, d: &DeclObj) -> bool {
        if let Some(side) = side_of(name).filter(|_| name != self.name) {
            let Some(values) = self.value_sequence(d, 1) else {
                return false;
            };
            if values.is_empty() {
                return false;
            }
            for s in self.sides.iter().flatten() {
                if s.special != values[0].special {
                    return false;
                }
            }
            if !self.can_override(side, &values[0]) {
                return true;
            }
            self.sides[side] = Some(values[0].clone());
            true
        } else if name == self.name {
            let Some(mut values) = self.value_sequence(d, 4) else {
                return false;
            };
            if values.is_empty() {
                return false;
            }
            match values.len() {
                1 => {
                    let t = values[0].clone();
                    values.push(t.clone());
                    values.push(t.clone());
                    values.push(t);
                }
                2 => {
                    let (t, r) = (values[0].clone(), values[1].clone());
                    values.push(t);
                    values.push(r);
                }
                3 => {
                    let r = values[1].clone();
                    values.push(r);
                }
                _ => {}
            }
            for v in values.iter().take(4) {
                for s in self.sides.iter().flatten() {
                    if s.special != v.special {
                        return false;
                    }
                }
            }
            for (i, v) in values.iter().enumerate().take(4) {
                if self.can_override(i, v) {
                    self.sides[i] = Some(v.clone());
                }
            }
            true
        } else {
            false
        }
    }

    fn is_ok_to_minimize(&self) -> bool {
        if self.sides.iter().all(|s| s.is_some()) {
            let imp = self
                .sides
                .iter()
                .filter(|s| s.as_ref().unwrap().important != Important::No)
                .count();
            return imp == 0 || imp == 4;
        }
        false
    }

    fn get_declaration(&self) -> DeclObj {
        let s: Vec<&SideVal> = self.sides.iter().map(|s| s.as_ref().unwrap()).collect();
        let strs: Vec<String> = s.iter().map(|v| css_gen(&v.node)).collect();
        let mut n = 4;
        if strs[3] == strs[1] {
            n = 3;
            if strs[2] == strs[0] {
                n = 2;
                if strs[1] == strs[0] {
                    n = 1;
                }
            }
        }
        let mut children: Vec<Node> = s[..n].iter().map(|v| v.node.clone()).collect();
        if let Some(h) = self.iehack.as_ref().filter(|h| !h.is_empty()) {
            children.push(Node::Identifier(h.clone()));
        }
        DeclObj {
            important: s[0].important.clone(),
            property: self.name.to_string(),
            value: Node::Value(children),
            id: 0,
            length: 0,
            fingerprint: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_numbers() {
        assert_eq!(pack_number("0.50"), ".5");
        assert_eq!(pack_number("-0.0"), "0");
        assert_eq!(pack_number("+.5"), ".5");
        assert_eq!(pack_number("007"), "7");
        assert_eq!(pack_number("100.00"), "100");
        assert_eq!(pack_number("1e3"), "1e3");
    }

    #[test]
    fn blocks() {
        let o = MinifyOptions::default();
        assert_eq!(
            minify_block(
                "font-family:'Arial Black', sans-serif;fill:#FF0000;stroke-width:0.50px",
                o
            )
            .unwrap(),
            "font-family:\"Arial Black\",sans-serif;fill:red;stroke-width:.5px"
        );
        assert_eq!(
            minify_block("fill:url(#a) ; opacity : .5 !important", o).unwrap(),
            "fill:url(#a);opacity:.5!important"
        );
        assert_eq!(
            minify_block("margin:0 0 0 0;color:rgb(255,0,0)", o).unwrap(),
            "margin:0;color:red"
        );
        assert_eq!(minify_block("fill:red;fill:blue", o).unwrap(), "fill:#00f");
    }

    #[test]
    fn sheets() {
        let o = MinifyOptions::default();
        assert_eq!(
            minify("svg .a, path#b > c{fill:red} @media screen and (max-width: 100px){.x{fill:blue}} .a{stroke:red}", None, o).unwrap(),
            "path#b>c,svg .a{fill:red}@media screen and (max-width:100px){.x{fill:#00f}}.a{stroke:red}"
        );
    }
}
