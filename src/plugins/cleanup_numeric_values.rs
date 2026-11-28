use super::Params;
use super::basic::visit_elements;
use crate::js;
use crate::tools::remove_leading_zero;
use crate::xast::Doc;

/// `^([-+]?\d*\.?\d+([eE][-+]?\d+)?)(px|pt|pc|mm|cm|m|in|ft|em|ex|%)?$`
/// Returns (number, unit).
pub fn match_numeric(v: &str) -> Option<(&str, &str)> {
    match_numeric_impl(v, false)
}

/// Like `match_numeric` but without the `$` anchor and unit: number prefix only.
pub fn match_numeric_prefix(v: &str) -> Option<(&str, &str)> {
    match_numeric_impl(v, true)
}

fn match_numeric_impl(v: &str, prefix: bool) -> Option<(&str, &str)> {
    let b = v.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let d1 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let has_d1 = i > d1;
    if i < b.len() && b[i] == b'.' {
        let j = i + 1;
        let mut k = j;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        if k > j {
            i = k;
        } else if !has_d1 {
            return None;
        }
        // "5." : \d+ must follow the dot, so the number is just "5" (dot left over)
    } else if !has_d1 {
        return None;
    }
    let units = [
        "px", "pt", "pc", "mm", "cm", "m", "in", "ft", "em", "ex", "%", "",
    ];
    let unit_ok = |s: &str| prefix || units.contains(&s);
    // try with exponent
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let k = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > k && unit_ok(&v[j..]) {
            return Some((&v[..j], &v[j..]));
        }
    }
    if unit_ok(&v[i..]) {
        Some((&v[..i], &v[i..]))
    } else {
        None
    }
}

fn split_viewbox(s: &str) -> Vec<&str> {
    // split(/(?:\s,?|,)\s*/g)
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if js::is_space(c) || c == ',' {
            out.push(&s[start..i]);
            if js::is_space(c)
                && let Some(&(_, ',')) = it.peek()
            {
                it.next();
            }
            while let Some(&(_, n)) = it.peek() {
                if js::is_space(n) {
                    it.next();
                } else {
                    break;
                }
            }
            start = it.peek().map_or(s.len(), |&(j, _)| j);
        }
    }
    out.push(&s[start..]);
    out
}

pub fn cleanup_numeric_values(doc: &mut Doc, params: &Params) {
    let precision = params.num("floatPrecision").unwrap_or(3.0) as usize;
    let leading_zero = params.bool("leadingZero", true);
    let default_px = params.bool("defaultPx", true);
    let convert_to_px = params.bool("convertToPx", true);
    visit_elements(doc, |doc, node, _| {
        if let Some(vb) = doc.attr(node, "viewBox") {
            let nums: Vec<String> = split_viewbox(js::trim(vb))
                .into_iter()
                .map(|v| {
                    let n = js::to_number(v);
                    if n.is_nan() {
                        v.to_string()
                    } else {
                        js::num_to_string(js::round_fixed(n, precision))
                    }
                })
                .collect();
            doc.set_attr(node, "viewBox", nums.join(" "));
        }
        for (name, value) in doc.attrs(node).0.clone() {
            if name == "version" {
                continue;
            }
            let Some((numstr, unit)) = match_numeric(&value) else {
                continue;
            };
            let n0 = js::to_number(numstr);
            let mut num = js::round_fixed(n0, precision);
            let mut units = unit;
            if convert_to_px && !units.is_empty() {
                let factor = match units {
                    "cm" => Some(96.0 / 2.54),
                    "mm" => Some(96.0 / 25.4),
                    "in" => Some(96.0),
                    "pt" => Some(4.0 / 3.0),
                    "pc" => Some(16.0),
                    "px" => Some(1.0),
                    _ => None,
                };
                if let Some(f) = factor {
                    let px = js::round_fixed(f * n0, precision);
                    if js::utf16_len(&js::num_to_string(px)) < js::utf16_len(&value) {
                        num = px;
                        units = "px";
                    }
                }
            }
            let s = if leading_zero {
                remove_leading_zero(num)
            } else {
                js::num_to_string(num)
            };
            if default_px && units == "px" {
                units = "";
            }
            doc.set_attr(node, &name, format!("{}{}", s, units));
        }
        false
    });
}
