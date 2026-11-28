//! Port of svgo's plugins/_transforms.js.

use crate::js::{self, math};
use crate::plugins::convert_shape_to_path::scan_numbers;
use crate::tools::push_num;

#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub name: &'static str,
    pub data: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct TransformParams {
    pub convert_to_shorts: bool,
    pub deg_precision: Option<f64>,
    pub float_precision: f64,
    pub transform_precision: f64,
    pub matrix_to_transform: bool,
    pub short_translate: bool,
    pub short_scale: bool,
    pub short_rotate: bool,
    pub remove_useless: bool,
    pub collapse_into_one: bool,
    pub leading_zero: bool,
    pub negative_extra_space: bool,
}

const NAMES: [&str; 6] = ["matrix", "translate", "scale", "rotate", "skewX", "skewY"];

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Try `\s*\(\s*(.+?)\s*\)[\s,]*` at `i`; returns (args, end).
fn match_args(s: &str, i: usize) -> Option<(&str, usize)> {
    let after_ws = js::trim_start(&s[i..]);
    let p = s.len() - after_ws.len();
    let rest = after_ws.strip_prefix('(')?;
    let open_end = s.len() - rest.len();
    // greedy leading \s*, backtracking
    let ws: Vec<usize> = std::iter::once(open_end)
        .chain(
            rest.char_indices()
                .take_while(|(_, c)| js::is_space(*c))
                .map(|(j, c)| open_end + j + c.len_utf8()),
        )
        .collect();
    let _ = p;
    for &start in ws.iter().rev() {
        let mut k = start;
        for c in s[start..].chars() {
            if is_line_terminator(c) {
                break;
            }
            k += c.len_utf8();
            // content = s[start..k], need \s*\)
            let tail = js::trim_start(&s[k..]);
            if let Some(after) = tail.strip_prefix(')') {
                let end = s.len()
                    - after
                        .trim_start_matches(|c: char| js::is_space(c) || c == ',')
                        .len();
                return Some((&s[start..k], end));
            }
        }
    }
    None
}

/// `transform2js`.
pub fn transform2js(s: &str) -> Vec<Transform> {
    let mut items: Vec<(Option<&'static str>, &str)> = Vec::new();
    let mut last = 0;
    let mut pos = 0;
    let b = s.as_bytes();
    while pos < b.len() {
        let mut found = None;
        for name in NAMES {
            if s[pos..].starts_with(name)
                && let Some((args, end)) = match_args(s, pos + name.len())
            {
                found = Some((name, args, end));
                break;
            }
        }
        match found {
            Some((name, args, end)) => {
                items.push((None, &s[last..pos]));
                items.push((Some(name), ""));
                items.push((None, args));
                last = end;
                pos = end;
            }
            None => {
                pos += s[pos..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    items.push((None, &s[last..]));
    let mut transforms: Vec<Transform> = Vec::new();
    let mut current: Option<usize> = None;
    for (name, text) in items {
        if let Some(n) = name {
            transforms.push(Transform {
                name: n,
                data: vec![],
            });
            current = Some(transforms.len() - 1);
        } else if !text.is_empty() {
            for num in scan_numbers(text) {
                if let Some(c) = current {
                    transforms[c].data.push(js::to_number(num));
                }
            }
        }
    }
    match current {
        Some(c) if !transforms[c].data.is_empty() => transforms,
        _ => vec![],
    }
}

fn rad(deg: f64) -> f64 {
    deg * std::f64::consts::PI / 180.0
}
fn deg(r: f64) -> f64 {
    r * 180.0 / std::f64::consts::PI
}

/// `x[i]` with JS semantics for missing entries (`undefined` -> NaN math).
fn at(x: &[f64], i: usize) -> f64 {
    x.get(i).copied().unwrap_or(f64::NAN)
}

pub fn multiply(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (a, b) = (pad6(a), pad6(b));
    vec![
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn pad6(x: &[f64]) -> [f64; 6] {
    [at(x, 0), at(x, 1), at(x, 2), at(x, 3), at(x, 4), at(x, 5)]
}

fn get(d: &[f64], i: usize) -> Option<f64> {
    d.get(i).copied()
}

/// JS truthiness of `data[i]`.
fn truthy(d: &[f64], i: usize) -> bool {
    get(d, i).is_some_and(|x| x != 0.0 && !x.is_nan())
}

/// `x || 0`
fn or0(d: &[f64], i: usize) -> f64 {
    if truthy(d, i) { d[i] } else { 0.0 }
}

pub fn transform_to_matrix(t: &Transform) -> Vec<f64> {
    let d = &t.data;
    match t.name {
        "matrix" => d.clone(),
        "translate" => vec![1.0, 0.0, 0.0, 1.0, get(d, 0).unwrap_or(f64::NAN), or0(d, 1)],
        "scale" => {
            let sx = get(d, 0).unwrap_or(f64::NAN);
            vec![sx, 0.0, 0.0, get(d, 1).unwrap_or(sx), 0.0, 0.0]
        }
        "rotate" => {
            let a = rad(get(d, 0).unwrap_or(f64::NAN));
            let cos = math::cos(a);
            let sin = math::sin(a);
            let cx = or0(d, 1);
            let cy = or0(d, 2);
            vec![
                cos,
                sin,
                -sin,
                cos,
                (1.0 - cos) * cx + sin * cy,
                (1.0 - cos) * cy - sin * cx,
            ]
        }
        "skewX" => vec![
            1.0,
            0.0,
            math::tan(rad(get(d, 0).unwrap_or(f64::NAN))),
            1.0,
            0.0,
            0.0,
        ],
        "skewY" => vec![
            1.0,
            math::tan(rad(get(d, 0).unwrap_or(f64::NAN))),
            0.0,
            1.0,
            0.0,
            0.0,
        ],
        _ => unreachable!(),
    }
}

pub fn transforms_multiply(ts: &[Transform]) -> Transform {
    let mats: Vec<Vec<f64>> = ts.iter().map(transform_to_matrix).collect();
    let data = match mats.split_first() {
        None => vec![],
        Some((first, rest)) => rest.iter().fold(first.clone(), |acc, m| multiply(&acc, m)),
    };
    Transform {
        name: "matrix",
        data,
    }
}

fn decompose_qrab(m: &[f64]) -> Option<Vec<Transform>> {
    let (a, b, c, d, e, f) = (at(m, 0), at(m, 1), at(m, 2), at(m, 3), at(m, 4), at(m, 5));
    let delta = a * d - b * c;
    if delta == 0.0 {
        return None;
    }
    let r = math::hypot(a, b);
    if r == 0.0 {
        return None;
    }
    let mut out = Vec::new();
    let cos = a / r;
    if (e != 0.0 && !e.is_nan()) || (f != 0.0 && !f.is_nan()) {
        out.push(Transform {
            name: "translate",
            data: vec![e, f],
        });
    }
    if cos != 1.0 {
        let ang = math::acos(cos);
        out.push(Transform {
            name: "rotate",
            data: vec![deg(if b < 0.0 { -ang } else { ang }), 0.0, 0.0],
        });
    }
    let sx = r;
    let sy = delta / sx;
    if sx != 1.0 || sy != 1.0 {
        out.push(Transform {
            name: "scale",
            data: vec![sx, sy],
        });
    }
    let ac_bd = a * c + b * d;
    if ac_bd != 0.0 && !ac_bd.is_nan() {
        out.push(Transform {
            name: "skewX",
            data: vec![deg(math::atan(ac_bd / (a * a + b * b)))],
        });
    }
    Some(out)
}

fn decompose_qrcd(m: &[f64]) -> Option<Vec<Transform>> {
    let (a, b, c, d, e, f) = (at(m, 0), at(m, 1), at(m, 2), at(m, 3), at(m, 4), at(m, 5));
    let delta = a * d - b * c;
    if delta == 0.0 {
        return None;
    }
    let s = math::hypot(c, d);
    if s == 0.0 {
        return None;
    }
    let mut out = Vec::new();
    if (e != 0.0 && !e.is_nan()) || (f != 0.0 && !f.is_nan()) {
        out.push(Transform {
            name: "translate",
            data: vec![e, f],
        });
    }
    let ang = std::f64::consts::PI / 2.0 - (if d < 0.0 { -1.0 } else { 1.0 }) * math::acos(-c / s);
    out.push(Transform {
        name: "rotate",
        data: vec![deg(ang), 0.0, 0.0],
    });
    let sx = delta / s;
    let sy = s;
    if sx != 1.0 || sy != 1.0 {
        out.push(Transform {
            name: "scale",
            data: vec![sx, sy],
        });
    }
    let ac_bd = a * c + b * d;
    if ac_bd != 0.0 && !ac_bd.is_nan() {
        out.push(Transform {
            name: "skewY",
            data: vec![deg(math::atan(ac_bd / (c * c + d * d)))],
        });
    }
    Some(out)
}

fn merge_translate_and_rotate(tx: f64, ty: f64, a: f64) -> Transform {
    let r = rad(a);
    let d = 1.0 - math::cos(r);
    let e = math::sin(r);
    let cy = (d * ty + e * tx) / (d * d + e * e);
    let cx = (tx - e * cy) / d;
    Transform {
        name: "rotate",
        data: vec![a, cx, cy],
    }
}

fn is_identity(t: &Transform) -> bool {
    match t.name {
        "rotate" | "skewX" | "skewY" => get(&t.data, 0) == Some(0.0),
        "scale" => get(&t.data, 0) == Some(1.0) && get(&t.data, 1) == Some(1.0),
        "translate" => get(&t.data, 0) == Some(0.0) && get(&t.data, 1) == Some(0.0),
        _ => false,
    }
}

fn create_scale(data: &[f64]) -> Transform {
    let n = if get(data, 0) == get(data, 1) && !data.is_empty() && data.len() > 1 {
        1
    } else {
        2
    };
    Transform {
        name: "scale",
        data: data[..n.min(data.len())].to_vec(),
    }
}

fn optimize(rounded: &[Transform], raw: &[Transform]) -> Vec<Transform> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < rounded.len() {
        let t = &rounded[index];
        if is_identity(t) {
            index += 1;
            continue;
        }
        let data = &t.data;
        match t.name {
            "rotate" => {
                if get(data, 0) == Some(180.0) || get(data, 0) == Some(-180.0) {
                    match rounded.get(index + 1) {
                        Some(next) if next.name == "scale" => {
                            let neg: Vec<f64> = next.data.iter().map(|v| -v).collect();
                            out.push(create_scale(&neg));
                            index += 1;
                        }
                        _ => out.push(Transform {
                            name: "scale",
                            data: vec![-1.0],
                        }),
                    }
                    index += 1;
                    continue;
                }
                let n = if truthy(data, 1) || truthy(data, 2) {
                    3
                } else {
                    1
                };
                out.push(Transform {
                    name: "rotate",
                    data: data[..n.min(data.len())].to_vec(),
                });
            }
            "scale" => out.push(create_scale(data)),
            "skewX" | "skewY" => out.push(Transform {
                name: t.name,
                data: data[..1.min(data.len())].to_vec(),
            }),
            "translate" => {
                if let Some(next) = rounded.get(index + 1) {
                    let n0 = get(&next.data, 0);
                    if next.name == "rotate"
                        && n0 != Some(180.0)
                        && n0 != Some(-180.0)
                        && n0 != Some(0.0)
                        && get(&next.data, 1) == Some(0.0)
                        && get(&next.data, 2) == Some(0.0)
                    {
                        let rd = &raw[index].data;
                        out.push(merge_translate_and_rotate(
                            rd[0],
                            rd[1],
                            raw[index + 1].data[0],
                        ));
                        index += 2;
                        continue;
                    }
                }
                let n = if truthy(data, 1) { 2 } else { 1 };
                out.push(Transform {
                    name: "translate",
                    data: data[..n.min(data.len())].to_vec(),
                });
            }
            _ => {}
        }
        index += 1;
    }
    if out.is_empty() {
        out.push(Transform {
            name: "scale",
            data: vec![1.0],
        });
    }
    out
}

pub fn matrix_to_transform(orig: &Transform, p: &TransformParams) -> Vec<Transform> {
    let mut decomposed = Vec::new();
    if let Some(d) = decompose_qrab(&orig.data) {
        decomposed.push(d);
    }
    if let Some(d) = decompose_qrcd(&orig.data) {
        decomposed.push(d);
    }
    let mut shortest: Option<Vec<Transform>> = None;
    let mut shortest_len = usize::MAX;
    for decomposition in &decomposed {
        let rounded: Vec<Transform> = decomposition
            .iter()
            .map(|t| round_transform(t.clone(), p))
            .collect();
        let mut optimized = optimize(&rounded, decomposition);
        let len = js2transform(&mut optimized, p).len();
        if len < shortest_len {
            shortest = Some(optimized);
            shortest_len = len;
        }
    }
    shortest.unwrap_or_else(|| vec![orig.clone()])
}

fn round_all(d: &[f64]) -> Vec<f64> {
    d.iter().map(|&x| js::round(x)).collect()
}

fn smart_round(precision: f64, data: &mut [f64]) {
    let p = precision as i32;
    let tolerance = js::round_fixed(math_pow(0.1, precision), p as usize);
    for i in (0..data.len()).rev() {
        if js::svgo_to_fixed(data[i], p) != data[i] {
            let rounded = js::round_fixed(data[i], (p - 1).max(0) as usize);
            data[i] = if js::round_fixed((rounded - data[i]).abs(), (p + 1) as usize) >= tolerance {
                js::round_fixed(data[i], p as usize)
            } else {
                rounded
            };
        }
    }
}

fn math_pow(b: f64, e: f64) -> f64 {
    if e.fract() == 0.0 && e.abs() < 64.0 {
        b.powi(e as i32)
    } else {
        b.powf(e)
    }
}

fn deg_round(d: &[f64], p: &TransformParams) -> Vec<f64> {
    match p.deg_precision {
        Some(dp) if dp >= 1.0 && p.float_precision < 20.0 => {
            let mut v = d.to_vec();
            smart_round(dp, &mut v);
            v
        }
        _ => round_all(d),
    }
}

fn float_round(d: &[f64], p: &TransformParams) -> Vec<f64> {
    if p.float_precision >= 1.0 && p.float_precision < 20.0 {
        let mut v = d.to_vec();
        smart_round(p.float_precision, &mut v);
        v
    } else {
        round_all(d)
    }
}

fn transform_round(d: &[f64], p: &TransformParams) -> Vec<f64> {
    if p.transform_precision >= 1.0 && p.float_precision < 20.0 {
        let mut v = d.to_vec();
        smart_round(p.transform_precision, &mut v);
        v
    } else {
        round_all(d)
    }
}

pub fn round_transform(mut t: Transform, p: &TransformParams) -> Transform {
    round_transform_mut(&mut t, p);
    t
}

pub fn round_transform_mut(t: &mut Transform, p: &TransformParams) {
    let d = &t.data;
    t.data = match t.name {
        "translate" => float_round(d, p),
        "rotate" => {
            let k = 1.min(d.len());
            let mut v = deg_round(&d[..k], p);
            v.extend(float_round(&d[k..], p));
            v
        }
        "skewX" | "skewY" => deg_round(d, p),
        "scale" => transform_round(d, p),
        "matrix" => {
            let k = 4.min(d.len());
            let mut v = transform_round(&d[..k], p);
            v.extend(float_round(&d[k..], p));
            v
        }
        _ => return,
    };
}

/// svgo `cleanupOutData`.
pub fn cleanup_out_data(
    data: &[f64],
    leading_zero: bool,
    negative_extra_space: bool,
    no_space_after_flags: bool,
    command: Option<char>,
) -> String {
    let mut s = String::new();
    cleanup_out_data_into(
        &mut s,
        data,
        leading_zero,
        negative_extra_space,
        no_space_after_flags,
        command,
    );
    s
}

/// `cleanupOutData` appending to `s`.
pub fn cleanup_out_data_into(
    s: &mut String,
    data: &[f64],
    leading_zero: bool,
    negative_extra_space: bool,
    no_space_after_flags: bool,
    command: Option<char>,
) {
    let mut prev = 0.0;
    for (i, &item) in data.iter().enumerate() {
        let mut delim = i != 0;
        if no_space_after_flags && matches!(command, Some('A') | Some('a')) {
            let pos = i % 7;
            if pos == 4 || pos == 5 {
                delim = false;
            }
        }
        // removeLeadingZero(x) starts with "." exactly for 1e-6 <= x < 1
        let starts_with_dot = leading_zero && (1e-6..1.0).contains(&item);
        if negative_extra_space && delim && (item < 0.0 || (starts_with_dot && prev % 1.0 != 0.0)) {
            delim = false;
        }
        if delim {
            s.push(' ');
        }
        if leading_zero {
            push_num(s, item);
        } else {
            js::write_num(s, item);
        }
        prev = item;
    }
}

/// `js2transform`: rounds each transform in place, then stringifies.
pub fn js2transform(ts: &mut [Transform], p: &TransformParams) -> String {
    let mut out = String::new();
    for t in ts.iter_mut() {
        round_transform_mut(t, p);
        out.push_str(t.name);
        out.push('(');
        out.push_str(&cleanup_out_data(
            &t.data,
            p.leading_zero,
            p.negative_extra_space,
            false,
            None,
        ));
        out.push(')');
    }
    out
}

/// `transformArc`.
pub fn transform_arc(cursor: [f64; 2], arc: &mut [f64], t: &[f64]) {
    let x = arc[5] - cursor[0];
    let y = arc[6] - cursor[1];
    let mut a = arc[0];
    let mut b = arc[1];
    let rot = arc[2] * std::f64::consts::PI / 180.0;
    let cos = math::cos(rot);
    let sin = math::sin(rot);
    if a > 0.0 && b > 0.0 {
        let p1 = x * cos + y * sin;
        let p2 = y * cos - x * sin;
        let mut h = (p1 * p1) / (4.0 * a * a) + (p2 * p2) / (4.0 * b * b);
        if h > 1.0 {
            h = h.sqrt();
            a *= h;
            b *= h;
        }
    }
    let ellipse = [a * cos, a * sin, -b * sin, b * cos, 0.0, 0.0];
    let m = multiply(t, &ellipse);
    let last_col = m[2] * m[2] + m[3] * m[3];
    let square_sum = m[0] * m[0] + m[1] * m[1] + last_col;
    let root = math::hypot(m[0] - m[3], m[1] + m[2]) * math::hypot(m[0] + m[3], m[1] - m[2]);
    if root == 0.0 || root.is_nan() {
        let v = (square_sum / 2.0).sqrt();
        arc[0] = v;
        arc[1] = v;
        arc[2] = 0.0;
    } else {
        let major_sqr = (square_sum + root) / 2.0;
        let minor_sqr = (square_sum - root) / 2.0;
        let major = (major_sqr - last_col).abs() > 1e-6;
        let sub = (if major { major_sqr } else { minor_sqr }) - last_col;
        let rows_sum = m[0] * m[2] + m[1] * m[3];
        let term1 = m[0] * sub + m[2] * rows_sum;
        let term2 = m[1] * sub + m[3] * rows_sum;
        arc[0] = major_sqr.sqrt();
        arc[1] = minor_sqr.sqrt();
        let sign = if if major { term2 < 0.0 } else { term1 > 0.0 } {
            -1.0
        } else {
            1.0
        };
        arc[2] = sign
            * math::acos((if major { term1 } else { term2 }) / math::hypot(term1, term2))
            * 180.0
            / std::f64::consts::PI;
    }
    if (t[0] < 0.0) != (t[3] < 0.0) {
        arc[4] = 1.0 - arc[4];
    }
}
