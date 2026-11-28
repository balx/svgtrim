use super::Params;
use super::basic::visit_elements;
use crate::js;
use crate::path::{PathItem, stringify_path_data};
use crate::xast::Doc;

/// Matches of `/[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?/g`.
pub fn scan_numbers(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if let Some(e) = number_at(b, i) {
            out.push(&s[i..e]);
            i = e;
        } else {
            i += 1;
        }
    }
    out
}

fn number_at(b: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let d = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    } else if i > d {
        if i < b.len() && b[i] == b'.' {
            i += 1;
        }
    } else {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let k = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > k {
            i = j;
        }
    }
    Some(i)
}

fn num_attr(doc: &Doc, node: usize, name: &str) -> f64 {
    js::to_number(
        doc.attr(node, name)
            .filter(|v| !v.is_empty())
            .unwrap_or("0"),
    )
}

fn item(c: char, args: Vec<f64>) -> PathItem {
    PathItem {
        command: c,
        args: crate::path::Args::from_slice(&args),
    }
}

pub fn convert_shape_to_path(doc: &mut Doc, params: &Params) {
    let convert_arcs = params.bool("convertArcs", false);
    let precision = params.num("floatPrecision").map(|p| p as i32);
    visit_elements(doc, |doc, node, parent| {
        if doc.is(node, "rect")
            && doc.has_attr(node, "width")
            && doc.has_attr(node, "height")
            && !doc.has_attr(node, "rx")
            && !doc.has_attr(node, "ry")
        {
            let x = num_attr(doc, node, "x");
            let y = num_attr(doc, node, "y");
            let w = js::to_number(doc.attr(node, "width").unwrap());
            let h = js::to_number(doc.attr(node, "height").unwrap());
            if (x - y + w - h).is_nan() {
                return false;
            }
            let pd = vec![
                item('M', vec![x, y]),
                item('H', vec![x + w]),
                item('V', vec![y + h]),
                item('H', vec![x]),
                item('z', vec![]),
            ];
            doc.set_name(node, "path");
            doc.set_attr(node, "d", stringify_path_data(&pd, precision, false));
            for a in ["x", "y", "width", "height"] {
                doc.remove_attr(node, a);
            }
        }
        if doc.is(node, "line") {
            let x1 = num_attr(doc, node, "x1");
            let y1 = num_attr(doc, node, "y1");
            let x2 = num_attr(doc, node, "x2");
            let y2 = num_attr(doc, node, "y2");
            if (x1 - y1 + x2 - y2).is_nan() {
                return false;
            }
            let pd = vec![item('M', vec![x1, y1]), item('L', vec![x2, y2])];
            doc.set_name(node, "path");
            doc.set_attr(node, "d", stringify_path_data(&pd, precision, false));
            for a in ["x1", "y1", "x2", "y2"] {
                doc.remove_attr(node, a);
            }
        }
        if (doc.is(node, "polyline") || doc.is(node, "polygon")) && doc.has_attr(node, "points") {
            let coords: Vec<f64> = scan_numbers(doc.attr(node, "points").unwrap())
                .into_iter()
                .map(js::to_number)
                .collect();
            if coords.len() < 4 {
                doc.detach(node, parent);
                return false;
            }
            let mut pd = Vec::new();
            for (i, ch) in coords.chunks(2).enumerate() {
                pd.push(item(if i == 0 { 'M' } else { 'L' }, ch.to_vec()));
            }
            if doc.is(node, "polygon") {
                pd.push(item('z', vec![]));
            }
            doc.set_name(node, "path");
            doc.set_attr(node, "d", stringify_path_data(&pd, precision, false));
            doc.remove_attr(node, "points");
        }
        if doc.is(node, "circle") && convert_arcs {
            let cx = num_attr(doc, node, "cx");
            let cy = num_attr(doc, node, "cy");
            let r = num_attr(doc, node, "r");
            if (cx - cy + r).is_nan() {
                return false;
            }
            let pd = vec![
                item('M', vec![cx, cy - r]),
                item('A', vec![r, r, 0.0, 1.0, 0.0, cx, cy + r]),
                item('A', vec![r, r, 0.0, 1.0, 0.0, cx, cy - r]),
                item('z', vec![]),
            ];
            doc.set_name(node, "path");
            doc.set_attr(node, "d", stringify_path_data(&pd, precision, false));
            for a in ["cx", "cy", "r"] {
                doc.remove_attr(node, a);
            }
        }
        if doc.is(node, "ellipse") && convert_arcs {
            let cx = num_attr(doc, node, "cx");
            let cy = num_attr(doc, node, "cy");
            let rx = num_attr(doc, node, "rx");
            let ry = num_attr(doc, node, "ry");
            if (cx - cy + rx - ry).is_nan() {
                return false;
            }
            let pd = vec![
                item('M', vec![cx, cy - ry]),
                item('A', vec![rx, ry, 0.0, 1.0, 0.0, cx, cy + ry]),
                item('A', vec![rx, ry, 0.0, 1.0, 0.0, cx, cy - ry]),
                item('z', vec![]),
            ];
            doc.set_name(node, "path");
            doc.set_attr(node, "d", stringify_path_data(&pd, precision, false));
            for a in ["cx", "cy", "rx", "ry"] {
                doc.remove_attr(node, a);
            }
        }
        false
    });
}
