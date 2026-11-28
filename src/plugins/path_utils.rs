//! Port of svgo's plugins/_path.js.

use crate::js::math;
use crate::path::{PathItem, parse_path_data, stringify_path_data};
use crate::xast::{Doc, NodeId};

/// `path2js` (with svgo's per-element cache). The cached data is moved out;
/// callers hand it back with `put_path` or `js2path`.
pub fn take_path(doc: &mut Doc, node: NodeId) -> Vec<PathItem> {
    if let Some(p) = doc.path_js.remove(&node) {
        return p;
    }
    let mut data = parse_path_data(doc.attr(node, "d").unwrap_or(""));
    if let Some(first) = data.first_mut()
        && first.command == 'm'
    {
        first.command = 'M';
    }
    data
}

pub fn put_path(doc: &mut Doc, node: NodeId, data: Vec<PathItem>) {
    doc.path_js.insert(node, data);
}

/// `js2path`.
pub fn js2path(
    doc: &mut Doc,
    node: NodeId,
    data: Vec<PathItem>,
    precision: Option<i32>,
    no_space_after_flags: bool,
) {
    let mut out: Vec<PathItem> = Vec::with_capacity(data.len());
    for item in &data {
        if !out.is_empty() && (item.command == 'M' || item.command == 'm') {
            let last = out.last().unwrap();
            if last.command == 'M' || last.command == 'm' {
                out.pop();
            }
        }
        out.push(item.clone());
    }
    doc.set_attr(
        node,
        "d",
        stringify_path_data(&out, precision, no_space_after_flags),
    );
    doc.path_js.insert(node, data);
}

pub fn convert_relative_to_absolute(data: &[PathItem]) -> Vec<PathItem> {
    let mut out = Vec::with_capacity(data.len());
    let mut start = [0.0, 0.0];
    let mut cursor = [0.0, 0.0];
    for item in data {
        let mut command = item.command;
        let mut args = item.args.clone();
        let g = |a: &crate::path::Args, i: usize| a.get(i).copied().unwrap_or(f64::NAN);
        if command == 'm' {
            args[0] += cursor[0];
            args[1] += cursor[1];
            command = 'M';
        }
        if command == 'M' {
            cursor = [g(&args, 0), g(&args, 1)];
            start = cursor;
        }
        if command == 'h' {
            args[0] += cursor[0];
            command = 'H';
        }
        if command == 'H' {
            cursor[0] = args[0];
        }
        if command == 'v' {
            args[0] += cursor[1];
            command = 'V';
        }
        if command == 'V' {
            cursor[1] = args[0];
        }
        if command == 'l' {
            args[0] += cursor[0];
            args[1] += cursor[1];
            command = 'L';
        }
        if command == 'L' {
            cursor = [args[0], args[1]];
        }
        if command == 'c' {
            for k in 0..6 {
                args[k] += cursor[k % 2];
            }
            command = 'C';
        }
        if command == 'C' {
            cursor = [args[4], args[5]];
        }
        if command == 's' {
            for k in 0..4 {
                args[k] += cursor[k % 2];
            }
            command = 'S';
        }
        if command == 'S' {
            cursor = [args[2], args[3]];
        }
        if command == 'q' {
            for k in 0..4 {
                args[k] += cursor[k % 2];
            }
            command = 'Q';
        }
        if command == 'Q' {
            cursor = [args[2], args[3]];
        }
        if command == 't' {
            args[0] += cursor[0];
            args[1] += cursor[1];
            command = 'T';
        }
        if command == 'T' {
            cursor = [args[0], args[1]];
        }
        if command == 'a' {
            args[5] += cursor[0];
            args[6] += cursor[1];
            command = 'A';
        }
        if command == 'A' {
            cursor = [args[5], args[6]];
        }
        if command == 'z' || command == 'Z' {
            cursor = start;
            command = 'z';
        }
        out.push(PathItem { command, args });
    }
    out
}

#[derive(Clone, Default, Debug)]
struct Point {
    list: Vec<[f64; 2]>,
    min_x: usize,
    min_y: usize,
    max_x: usize,
    max_y: usize,
}

#[derive(Default)]
struct Points {
    list: Vec<Point>,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

fn add_point(points: &mut Points, sub: usize, point: [f64; 2]) {
    let has_list = !points.list.is_empty();
    let path = &mut points.list[sub];
    let empty = path.list.is_empty();
    if empty || point[1] > path.list[path.max_y][1] {
        path.max_y = path.list.len();
        points.max_y = if has_list {
            js_max(point[1], points.max_y)
        } else {
            point[1]
        };
    }
    let path = &mut points.list[sub];
    if empty || point[0] > path.list[path.max_x][0] {
        path.max_x = path.list.len();
        points.max_x = if has_list {
            js_max(point[0], points.max_x)
        } else {
            point[0]
        };
    }
    let path = &mut points.list[sub];
    if empty || point[1] < path.list[path.min_y][1] {
        path.min_y = path.list.len();
        points.min_y = if has_list {
            js_min(point[1], points.min_y)
        } else {
            point[1]
        };
    }
    let path = &mut points.list[sub];
    if empty || point[0] < path.list[path.min_x][0] {
        path.min_x = path.list.len();
        points.min_x = if has_list {
            js_min(point[0], points.min_x)
        } else {
            point[0]
        };
    }
    points.list[sub].list.push(point);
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

fn gather_points(path: &[PathItem]) -> Points {
    let mut points = Points::default();
    // Points whose subPath isn't attached to `points.list` (before the first M) are dropped.
    let mut detached = Point::default();
    let mut prev_ctrl = [f64::NAN, f64::NAN];
    for i in 0..path.len() {
        let item = &path[i];
        let mut in_list = !points.list.is_empty();
        if !in_list {
            detached = Point::default();
        }
        let prev = if i == 0 { None } else { Some(&path[i - 1]) };
        let sub_last = |points: &Points, detached: &Point, in_list: bool| -> Option<[f64; 2]> {
            let l = if in_list {
                &points.list[points.list.len() - 1].list
            } else {
                &detached.list
            };
            l.last().copied()
        };
        let mut base = sub_last(&points, &detached, in_list);
        let data = &item.args;
        let g = |i: usize| data.get(i).copied().unwrap_or(f64::NAN);
        let mut ctrl = base;
        // add to the current subpath
        macro_rules! add {
            ($p:expr) => {{
                let p = $p;
                if in_list {
                    let idx = points.list.len() - 1;
                    add_point(&mut points, idx, p);
                } else {
                    let mut tmp = Points {
                        list: vec![std::mem::take(&mut detached)],
                        ..Default::default()
                    };
                    add_point(&mut tmp, 0, p);
                    detached = tmp.list.pop().unwrap();
                }
            }};
        }
        match item.command {
            'M' => {
                points.list.push(Point::default());
                in_list = true;
            }
            'H' => {
                if let Some(b) = base {
                    add!([g(0), b[1]]);
                }
            }
            'V' => {
                if let Some(b) = base {
                    add!([b[0], g(0)]);
                }
            }
            'Q' => {
                add!([g(0), g(1)]);
                prev_ctrl = [g(2) - g(0), g(3) - g(1)];
            }
            'T' => {
                if let (Some(b), Some(p)) = (base, prev)
                    && (p.command == 'Q' || p.command == 'T')
                {
                    let c = [b[0] + prev_ctrl[0], b[1] + prev_ctrl[1]];
                    add!(c);
                    prev_ctrl = [g(0) - c[0], g(1) - c[1]];
                }
            }
            'C' => {
                if let Some(b) = base {
                    add!([0.5 * (b[0] + g(0)), 0.5 * (b[1] + g(1))]);
                }
                add!([0.5 * (g(0) + g(2)), 0.5 * (g(1) + g(3))]);
                add!([0.5 * (g(2) + g(4)), 0.5 * (g(3) + g(5))]);
                prev_ctrl = [g(4) - g(2), g(5) - g(3)];
            }
            'S' => {
                if let (Some(b), Some(p)) = (base, prev)
                    && (p.command == 'C' || p.command == 'S')
                {
                    add!([b[0] + 0.5 * prev_ctrl[0], b[1] + 0.5 * prev_ctrl[1]]);
                    ctrl = Some([b[0] + prev_ctrl[0], b[1] + prev_ctrl[1]]);
                }
                if let Some(c) = ctrl {
                    add!([0.5 * (c[0] + g(0)), 0.5 * (c[1] + g(1))]);
                }
                add!([0.5 * (g(0) + g(2)), 0.5 * (g(1) + g(3))]);
                prev_ctrl = [g(2) - g(0), g(3) - g(1)];
            }
            'A' => {
                if let Some(b0) = base {
                    let mut curves =
                        a2c(b0[0], b0[1], g(0), g(1), g(2), g(3), g(4), g(5), g(6), None);
                    while !curves.is_empty() {
                        let n = 6.min(curves.len());
                        let chunk: Vec<f64> = curves.drain(..n).collect();
                        let bp = base;
                        let c: Vec<f64> = chunk
                            .iter()
                            .enumerate()
                            .map(|(i, v)| v + bp.map_or(0.0, |b| b[i % 2]))
                            .collect();
                        let cg = |i: usize| c.get(i).copied().unwrap_or(f64::NAN);
                        if let Some(b) = base {
                            add!([0.5 * (b[0] + cg(0)), 0.5 * (b[1] + cg(1))]);
                        }
                        add!([0.5 * (cg(0) + cg(2)), 0.5 * (cg(1) + cg(3))]);
                        add!([0.5 * (cg(2) + cg(4)), 0.5 * (cg(3) + cg(5))]);
                        if !curves.is_empty() {
                            let nb = [c[c.len() - 2], c[c.len() - 1]];
                            base = Some(nb);
                            add!(nb);
                        }
                    }
                }
            }
            _ => {}
        }
        if data.len() >= 2 {
            add!([data[data.len() - 2], data[data.len() - 1]]);
        }
    }
    points
}

fn convex_hull(points: &mut Point) -> Point {
    let list = &mut points.list;
    crate::plugins::basic::js_sort(list, |a, b| {
        let v = if a[0] == b[0] {
            a[1] - b[1]
        } else {
            a[0] - b[0]
        };
        if v < 0.0 {
            -1
        } else if v > 0.0 {
            1
        } else {
            0
        }
    });
    let n = list.len();
    let mut lower: Vec<[f64; 2]> = Vec::new();
    let (mut min_y, mut bottom) = (0, 0);
    for i in 0..n {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], list[i]) <= 0.0
        {
            lower.pop();
        }
        if list[i][1] < list[min_y][1] {
            min_y = i;
            bottom = lower.len();
        }
        lower.push(list[i]);
    }
    let mut upper: Vec<[f64; 2]> = Vec::new();
    let mut max_y = n.wrapping_sub(1);
    let mut top = 0;
    for i in (0..n).rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], list[i]) <= 0.0
        {
            upper.pop();
        }
        if list[i][1] > list[max_y][1] {
            max_y = i;
            top = upper.len();
        }
        upper.push(list[i]);
    }
    upper.pop();
    lower.pop();
    let lower_len = lower.len();
    let mut hull = lower;
    hull.extend(upper);
    let len = hull.len();
    Point {
        list: hull,
        min_x: 0,
        max_x: lower_len,
        min_y: bottom,
        max_y: if len == 0 { 0 } else { (lower_len + top) % len },
    }
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn minus(v: [f64; 2]) -> [f64; 2] {
    [-v[0], -v[1]]
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn orth(v: [f64; 2], from: [f64; 2]) -> [f64; 2] {
    let o = [-v[1], v[0]];
    if dot(o, minus(from)) < 0.0 {
        minus(o)
    } else {
        o
    }
}

fn support_point(poly: &Point, d: [f64; 2]) -> [f64; 2] {
    let n = poly.list.len();
    let mut index = if d[1] >= 0.0 {
        if d[0] < 0.0 { poly.max_y } else { poly.max_x }
    } else if d[0] < 0.0 {
        poly.min_x
    } else {
        poly.min_y
    };
    let mut max = f64::NEG_INFINITY;
    loop {
        let value = dot(
            poly.list
                .get(index)
                .copied()
                .unwrap_or([f64::NAN, f64::NAN]),
            d,
        );
        // JS `while (value > max)`: NaN stops the loop too
        if value.partial_cmp(&max) != Some(std::cmp::Ordering::Greater) {
            break;
        }
        max = value;
        index = (index + 1) % n;
    }
    poly.list[(if index == 0 { n } else { index }) - 1]
}

fn get_support(a: &Point, b: &Point, d: [f64; 2]) -> [f64; 2] {
    sub(support_point(a, d), support_point(b, minus(d)))
}

fn process_simplex(simplex: &mut Vec<[f64; 2]>, direction: &mut [f64; 2]) -> bool {
    if simplex.len() == 2 {
        let a = simplex[1];
        let b = simplex[0];
        let ao = minus(simplex[1]);
        let ab = sub(b, a);
        if dot(ao, ab) > 0.0 {
            *direction = orth(ab, a);
        } else {
            *direction = ao;
            simplex.remove(0);
        }
    } else {
        let a = simplex[2];
        let b = simplex[1];
        let c = simplex[0];
        let ab = sub(b, a);
        let ac = sub(c, a);
        let ao = minus(a);
        let acb = orth(ab, ac);
        let abc = orth(ac, ab);
        if dot(acb, ao) > 0.0 {
            if dot(ab, ao) > 0.0 {
                *direction = acb;
                simplex.remove(0);
            } else {
                *direction = ao;
                simplex.drain(0..2);
            }
        } else if dot(abc, ao) > 0.0 {
            if dot(ac, ao) > 0.0 {
                *direction = abc;
                simplex.remove(1);
            } else {
                *direction = ao;
                simplex.drain(0..2);
            }
        } else {
            return true;
        }
    }
    false
}

/// Precomputed `gatherPoints` data of a path for `intersects`. mergePaths
/// keeps one for the growing merged path instead of recomputing it for every
/// candidate (gatherPoints of a concatenation is the concatenation of the
/// subpaths when the appended path starts with an absolute M).
pub struct Prepared {
    points: Points,
    hulls: Vec<Option<Point>>,
}

impl Prepared {
    pub fn new(path: &[PathItem]) -> Prepared {
        let points = gather_points(&convert_relative_to_absolute(path));
        let n = points.list.len();
        Prepared {
            points,
            hulls: vec![None; n],
        }
    }

    /// Appends `other` (prepared from a path starting with `M`).
    pub fn append(&mut self, other: Prepared) {
        let p = &mut self.points;
        let o = other.points;
        p.max_x = js_max(p.max_x, o.max_x);
        p.max_y = js_max(p.max_y, o.max_y);
        p.min_x = js_min(p.min_x, o.min_x);
        p.min_y = js_min(p.min_y, o.min_y);
        p.list.extend(o.list);
        self.hulls.extend(other.hulls);
    }

    fn hull(&mut self, i: usize) -> &Point {
        if self.hulls[i].is_none() {
            let mut sub = self.points.list[i].clone();
            self.hulls[i] = Some(convex_hull(&mut sub));
        }
        self.hulls[i].as_ref().unwrap()
    }
}

/// `intersects`.
pub fn intersects(path1: &[PathItem], path2: &[PathItem]) -> bool {
    intersects_prepared(&mut Prepared::new(path1), &mut Prepared::new(path2))
}

pub fn intersects_prepared(a: &mut Prepared, b: &mut Prepared) -> bool {
    let (p1, p2) = (&a.points, &b.points);
    let bbox_disjoint = |s1: &Point, s2: &Point| {
        s1.list[s1.max_x][0] <= s2.list[s2.min_x][0]
            || s2.list[s2.max_x][0] <= s1.list[s1.min_x][0]
            || s1.list[s1.max_y][1] <= s2.list[s2.min_y][1]
            || s2.list[s2.max_y][1] <= s1.list[s1.min_y][1]
    };
    // every subpath starts with M and gets at least that point, so lists are non-empty
    let bbox_disjoint2 = |s1: &Point, s2: &Point| {
        !s1.list.is_empty() && !s2.list.is_empty() && bbox_disjoint(s1, s2)
    };
    if p1.max_x <= p2.min_x
        || p2.max_x <= p1.min_x
        || p1.max_y <= p2.min_y
        || p2.max_y <= p1.min_y
        || p1
            .list
            .iter()
            .all(|s1| p2.list.iter().all(|s2| bbox_disjoint2(s1, s2)))
    {
        return false;
    }
    let n1 = a.points.list.len();
    let n2 = b.points.list.len();
    for i in 0..n1 {
        if a.hull(i).list.len() < 3 {
            continue;
        }
        for j in 0..n2 {
            if b.hull(j).list.len() < 3 {
                continue;
            }
            let (h1, h2) = (a.hulls[i].as_ref().unwrap(), b.hulls[j].as_ref().unwrap());
            if gjk(h1, h2) {
                return true;
            }
        }
    }
    false
}

fn gjk(h1: &Point, h2: &Point) -> bool {
    let mut simplex = vec![get_support(h1, h2, [1.0, 0.0])];
    let mut direction = minus(simplex[0]);
    let mut iterations = 10000;
    loop {
        if iterations == 0 {
            eprintln!("Error: infinite loop while processing mergePaths plugin.");
            return true;
        }
        iterations -= 1;
        simplex.push(get_support(h1, h2, direction));
        if dot(direction, *simplex.last().unwrap()) <= 0.0 {
            return false;
        }
        if process_simplex(&mut simplex, &mut direction) {
            return true;
        }
    }
}

/// Snap.svg's arc to cubic conversion as used by svgo (including its quirks).
#[allow(clippy::too_many_arguments)]
pub fn a2c(
    mut x1: f64,
    mut y1: f64,
    mut rx: f64,
    mut ry: f64,
    angle: f64,
    large_arc: f64,
    sweep: f64,
    mut x2: f64,
    mut y2: f64,
    recursive: Option<[f64; 4]>,
) -> Vec<f64> {
    let pi = std::f64::consts::PI;
    let deg120 = pi * 120.0 / 180.0;
    let rad = pi / 180.0 * (if angle.is_nan() { 0.0 } else { angle });
    let rotate_x = |x: f64, y: f64, rad: f64| x * math::cos(rad) - y * math::sin(rad);
    let rotate_y = |x: f64, y: f64, rad: f64| x * math::sin(rad) + y * math::cos(rad);
    let mut res: Vec<f64> = Vec::new();
    let (mut f1, mut f2, cx, cy);
    match recursive {
        None => {
            x1 = rotate_x(x1, y1, -rad);
            y1 = rotate_y(x1, y1, -rad);
            x2 = rotate_x(x2, y2, -rad);
            y2 = rotate_y(x2, y2, -rad);
            let x = (x1 - x2) / 2.0;
            let y = (y1 - y2) / 2.0;
            let mut h = (x * x) / (rx * rx) + (y * y) / (ry * ry);
            if h > 1.0 {
                h = h.sqrt();
                rx *= h;
                ry *= h;
            }
            let rx2 = rx * rx;
            let ry2 = ry * ry;
            let k = (if large_arc == sweep { -1.0 } else { 1.0 })
                * ((rx2 * ry2 - rx2 * y * y - ry2 * x * x) / (rx2 * y * y + ry2 * x * x))
                    .abs()
                    .sqrt();
            cx = (k * rx * y) / ry + (x1 + x2) / 2.0;
            cy = (k * -ry * x) / rx + (y1 + y2) / 2.0;
            f1 = math::asin(crate::js::round_fixed((y1 - cy) / ry, 9));
            f2 = math::asin(crate::js::round_fixed((y2 - cy) / ry, 9));
            f1 = if x1 < cx { pi - f1 } else { f1 };
            f2 = if x2 < cx { pi - f2 } else { f2 };
            if f1 < 0.0 {
                f1 += pi * 2.0;
            }
            if f2 < 0.0 {
                f2 += pi * 2.0;
            }
            if sweep != 0.0 && !sweep.is_nan() && f1 > f2 {
                f1 -= pi * 2.0;
            }
            if !(sweep != 0.0 && !sweep.is_nan()) && f2 > f1 {
                f2 -= pi * 2.0;
            }
        }
        Some(r) => {
            f1 = r[0];
            f2 = r[1];
            cx = r[2];
            cy = r[3];
        }
    }
    let mut df = f2 - f1;
    if df.abs() > deg120 {
        let f2old = f2;
        let x2old = x2;
        let y2old = y2;
        f2 = f1
            + deg120
                * (if sweep != 0.0 && !sweep.is_nan() && f2 > f1 {
                    1.0
                } else {
                    -1.0
                });
        x2 = cx + rx * math::cos(f2);
        y2 = cy + ry * math::sin(f2);
        res = a2c(
            x2,
            y2,
            rx,
            ry,
            angle,
            0.0,
            sweep,
            x2old,
            y2old,
            Some([f2, f2old, cx, cy]),
        );
    }
    df = f2 - f1;
    let c1 = math::cos(f1);
    let s1 = math::sin(f1);
    let c2 = math::cos(f2);
    let s2 = math::sin(f2);
    let t = math::tan(df / 4.0);
    let hx = 4.0 / 3.0 * rx * t;
    let hy = 4.0 / 3.0 * ry * t;
    let mut m = vec![
        -hx * s1,
        hy * c1,
        x2 + hx * s2 - x1,
        y2 - hy * c2 - y1,
        x2 - x1,
        y2 - y1,
    ];
    if recursive.is_some() {
        m.extend(res);
        m
    } else {
        m.extend(res);
        let res = m;
        let mut out = Vec::with_capacity(res.len());
        for i in 0..res.len() {
            out.push(if i % 2 == 1 {
                rotate_y(res[i - 1], res[i], rad)
            } else {
                rotate_x(res[i], res.get(i + 1).copied().unwrap_or(f64::NAN), rad)
            });
        }
        out
    }
}
