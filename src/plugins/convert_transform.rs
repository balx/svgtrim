use super::Params;
use super::basic::visit_elements;
use super::transforms::*;
use crate::js;
use crate::xast::{Doc, NodeId};

pub fn params_from(p: &Params) -> TransformParams {
    TransformParams {
        convert_to_shorts: p.bool("convertToShorts", true),
        deg_precision: p.num("degPrecision"),
        float_precision: p.num("floatPrecision").unwrap_or(3.0),
        transform_precision: p.num("transformPrecision").unwrap_or(5.0),
        matrix_to_transform: p.bool("matrixToTransform", true),
        short_translate: p.bool("shortTranslate", true),
        short_scale: p.bool("shortScale", true),
        short_rotate: p.bool("shortRotate", true),
        remove_useless: p.bool("removeUseless", true),
        collapse_into_one: p.bool("collapseIntoOne", true),
        leading_zero: p.bool("leadingZero", true),
        negative_extra_space: p.bool("negativeExtraSpace", false),
    }
}

pub fn convert_transform(doc: &mut Doc, p: &Params) {
    let params = params_from(p);
    visit_elements(doc, |doc, node, _| {
        for attr in ["transform", "gradientTransform", "patternTransform"] {
            if doc.has_attr(node, attr) {
                convert(doc, node, attr, &params);
            }
        }
        false
    });
}

fn float_digits(n: f64) -> usize {
    let s = js::num_to_string(n);
    match s.find('.') {
        Some(i) => s.len() - i - 1,
        None => 0,
    }
}

fn define_precision(data: &[Transform], p: &TransformParams) -> TransformParams {
    let mut p = p.clone();
    let matrix_data: Vec<f64> = data
        .iter()
        .filter(|t| t.name == "matrix")
        .flat_map(|t| t.data.iter().take(4).copied())
        .collect();
    let mut digits = p.transform_precision;
    if !matrix_data.is_empty() {
        let maxfd = matrix_data.iter().map(|&n| float_digits(n)).max().unwrap() as f64;
        p.transform_precision = p.transform_precision.min(if maxfd != 0.0 {
            maxfd
        } else {
            p.transform_precision
        });
        digits = matrix_data
            .iter()
            .map(|&n| {
                js::num_to_string(n)
                    .bytes()
                    .filter(u8::is_ascii_digit)
                    .count()
            })
            .max()
            .unwrap() as f64;
    }
    if p.deg_precision.is_none() {
        p.deg_precision = Some(0f64.max(p.float_precision.min(digits - 2.0)));
    }
    p
}

fn convert(doc: &mut Doc, node: NodeId, attr: &str, params: &TransformParams) {
    let mut data = transform2js(doc.attr(node, attr).unwrap());
    let p = define_precision(&data, params);
    if p.collapse_into_one && data.len() > 1 {
        data = vec![transforms_multiply(&data)];
    }
    if p.convert_to_shorts {
        data = convert_to_shorts(data, &p);
    } else {
        for t in data.iter_mut() {
            round_transform_mut(t, &p);
        }
    }
    if p.remove_useless {
        data.retain(|t| !is_useless(t));
    }
    if data.is_empty() {
        doc.remove_attr(node, attr);
    } else {
        let s = js2transform(&mut data, &p);
        doc.set_attr(node, attr, s);
    }
}

fn truthy(d: &[f64], i: usize) -> bool {
    d.get(i).is_some_and(|x| *x != 0.0 && !x.is_nan())
}

fn convert_to_shorts(mut ts: Vec<Transform>, p: &TransformParams) -> Vec<Transform> {
    let mut i: isize = 0;
    while (i as usize) < ts.len() {
        let iu = i as usize;
        if p.matrix_to_transform && ts[iu].name == "matrix" {
            let mut decomposed = matrix_to_transform(&ts[iu], p);
            let a = js2transform(&mut decomposed, p).len();
            let b = js2transform(std::slice::from_mut(&mut ts[iu]), p).len();
            if a <= b {
                ts.splice(iu..iu + 1, decomposed);
            }
        }
        round_transform_mut(&mut ts[iu], p);
        let t = &mut ts[iu];
        if p.short_translate && t.name == "translate" && t.data.len() == 2 && !truthy(&t.data, 1) {
            t.data.pop();
        }
        if p.short_scale && t.name == "scale" && t.data.len() == 2 && t.data[0] == t.data[1] {
            t.data.pop();
        }
        if p.short_rotate
            && iu >= 2
            && ts[iu - 2].name == "translate"
            && ts[iu - 1].name == "rotate"
            && ts[iu].name == "translate"
        {
            let (a, c) = (&ts[iu - 2].data, &ts[iu].data);
            let eq = |k: usize| match (a.get(k), c.get(k)) {
                (Some(x), Some(y)) => *x == -*y,
                _ => false,
            };
            if eq(0) && eq(1) {
                let r = Transform {
                    name: "rotate",
                    data: vec![
                        ts[iu - 1].data.first().copied().unwrap_or(f64::NAN),
                        a[0],
                        a[1],
                    ],
                };
                ts.splice(iu - 2..iu + 1, [r]);
                i -= 2;
            }
        }
        i += 1;
    }
    ts
}

fn is_useless(t: &Transform) -> bool {
    let d = &t.data;
    let n = t.name;
    (matches!(n, "translate" | "rotate" | "skewX" | "skewY")
        && (d.len() == 1 || n == "rotate")
        && !truthy(d, 0))
        || (n == "translate" && !truthy(d, 0) && !truthy(d, 1))
        || (n == "scale" && d.first() == Some(&1.0) && (d.len() < 2 || d[1] == 1.0))
        || (n == "matrix"
            && d.first() == Some(&1.0)
            && d.get(3) == Some(&1.0)
            && !(truthy(d, 1) || truthy(d, 2) || truthy(d, 4) || truthy(d, 5)))
}
