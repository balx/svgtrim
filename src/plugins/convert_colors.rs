use super::Params;
use crate::collections::{COLORS_NAMES, COLORS_PROPS, COLORS_SHORT_NAMES};
use crate::js;
use crate::json::Json;
use crate::tools::{includes_css_var_reference, includes_url_reference};
use crate::xast::{Doc, NodeId, Visitor, visit};

fn lookup(table: &'static [(&str, &str)], k: &str) -> Option<&'static str> {
    table.iter().find(|(n, _)| *n == k).map(|(_, v)| *v)
}

/// rNumber = `([+-]?(?:\d*\.\d+|\d+\.?)%?)`; returns end index.
fn rgb_number(b: &[u8], mut i: usize) -> Option<usize> {
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let s = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    } else if i > s {
        if i < b.len() && b[i] == b'.' {
            i += 1;
        }
    } else {
        return None;
    }
    if i < b.len() && b[i] == b'%' {
        i += 1;
    }
    Some(i)
}

fn skip_ws(s: &str, i: usize) -> usize {
    s.len() - js::trim_start(&s[i..]).len()
}

fn parse_rgb(v: &str) -> Option<[String; 3]> {
    let rest = v.strip_prefix("rgb(")?;
    let off = v.len() - rest.len();
    let b = v.as_bytes();
    let mut i = skip_ws(v, off);
    let mut nums: Vec<String> = Vec::new();
    for k in 0..3 {
        let e = rgb_number(b, i)?;
        nums.push(v[i..e].to_string());
        i = e;
        if k < 2 {
            let j = skip_ws(v, i);
            if j < b.len() && b[j] == b',' {
                i = skip_ws(v, j + 1);
            } else if j > i {
                i = j;
            } else {
                return None;
            }
        }
    }
    i = skip_ws(v, i);
    if &v[i..] != ")" {
        return None;
    }
    Some([nums[0].clone(), nums[1].clone(), nums[2].clone()])
}

fn is_short_hex(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 7
        && b[0] == b'#'
        && b[1..].iter().all(u8::is_ascii_hexdigit)
        && b[1] == b[2]
        && b[3] == b[4]
        && b[5] == b[6]
}

pub fn convert_colors(doc: &mut Doc, params: &Params) {
    let current_color = params
        .get("currentColor")
        .cloned()
        .unwrap_or(Json::Bool(false));
    let names2hex = params.bool("names2hex", true);
    let rgb2hex = params.bool("rgb2hex", true);
    let convert_case = match params.get("convertCase") {
        None => Some("lower".to_string()),
        Some(Json::Str(s)) => Some(s.clone()),
        Some(v) if !v.truthy() => None,
        _ => Some("lower".to_string()),
    };
    let shorthex = params.bool("shorthex", true);
    let shortname = params.bool("shortname", true);
    struct V<F: FnMut(&mut Doc, NodeId, bool)> {
        mask: i32,
        f: F,
    }
    impl<F: FnMut(&mut Doc, NodeId, bool)> Visitor for V<F> {
        fn enter(&mut self, doc: &mut Doc, n: NodeId, _p: NodeId) -> bool {
            if doc.is_element(n) {
                if doc.is(n, "mask") {
                    self.mask += 1;
                }
                (self.f)(doc, n, self.mask == 0);
            }
            false
        }
        fn exit(&mut self, doc: &mut Doc, n: NodeId, _p: NodeId) {
            if doc.is(n, "mask") {
                self.mask -= 1;
            }
        }
    }
    let f = |doc: &mut Doc, node: NodeId, outside_mask: bool| {
        for (name, value) in doc.attrs(node).0.clone() {
            if !COLORS_PROPS.contains(&name.as_str()) {
                continue;
            }
            let mut val = value;
            if current_color.truthy() && outside_mask {
                let matched = match &current_color {
                    Json::Str(s) => &val == s,
                    _ => val != "none",
                };
                if matched {
                    val = "currentColor".into();
                }
            }
            if names2hex && let Some(h) = lookup(COLORS_NAMES, &val.to_lowercase()) {
                val = h.to_string();
            }
            if rgb2hex && let Some(nums) = parse_rgb(&val) {
                let n: Vec<f64> = nums
                    .iter()
                    .map(|m| {
                        let n = if m.contains('%') {
                            js::round(js::parse_float(m) * 2.55)
                        } else {
                            js::to_number(m)
                        };
                        n.clamp(0.0, 255.0)
                    })
                    .collect();
                let t = |x: f64| if x.is_nan() { 0i64 } else { x.trunc() as i64 };
                let hex = ((t(256.0 + n[0]) << 8 | t(n[1])) << 8) | t(n[2]);
                val = format!("#{}", &format!("{:x}", hex)[1..]).to_uppercase();
            }
            if let Some(case) = &convert_case
                && !includes_url_reference(&val)
                && !includes_css_var_reference(&val)
                && val != "currentColor"
            {
                if case == "lower" {
                    val = val.to_lowercase();
                } else if case == "upper" {
                    val = val.to_uppercase();
                }
            }
            if shorthex && is_short_hex(&val) {
                let b = val.as_bytes();
                val = format!("#{}{}{}", b[1] as char, b[3] as char, b[5] as char);
            }
            if shortname && let Some(n) = lookup(COLORS_SHORT_NAMES, &val.to_lowercase()) {
                val = n.to_string();
            }
            doc.set_attr(node, &name, val);
        }
    };
    visit(doc, &mut V { mask: 0, f });
}
