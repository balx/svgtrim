//! Port of svgo's plugins/convertPathData.js and plugins/applyTransforms.js.

use super::Params;
use super::path_utils::{js2path, put_path, take_path};
use super::transforms::{
    cleanup_out_data, cleanup_out_data_into, transform_arc, transform2js, transforms_multiply,
};
use crate::collections::{PATH_ELEMS, REFERENCES_PROPS};
use crate::js::{self, math};
use crate::json::Json;
use crate::path::{Args, PathItem};
use crate::style::{Computed, Stylesheet, collect_stylesheet, compute_style};
use crate::tools::{includes_url_reference, remove_leading_zero};
use crate::xast::{Doc, NodeId, Visitor, visit};
use std::f64::consts::PI;

#[derive(Clone, Debug)]
struct It {
    command: char,
    args: Args,
    base: [f64; 2],
    coords: [f64; 2],
    sdata: Option<Args>,
}

struct P {
    make_arcs: Option<(f64, f64)>,
    straight_curves: bool,
    convert_to_q: bool,
    line_shorthands: bool,
    convert_to_z: bool,
    curve_smooth_shorthands: bool,
    float_precision: Option<f64>,
    smart_arc_rounding: bool,
    remove_useless: bool,
    collapse_repeated: bool,
    utilize_absolute: bool,
    leading_zero: bool,
    negative_extra_space: bool,
    no_space_after_flags: bool,
    force_absolute_path: bool,
}

/// Values svgo keeps in module-level variables.
struct G {
    /// 10**p, 10**(p-1), 10**(p+1) for svgo's toFixed in strongRound
    pows: [f64; 3],
    precision: Option<f64>,
    error: f64,
    arc_threshold: f64,
    arc_tolerance: f64,
}

impl G {
    fn round_data(&self, data: &mut [f64]) {
        match self.precision {
            Some(p) if p > 0.0 && p < 20.0 => self.strong_round(data),
            _ => {
                for v in data.iter_mut().rev() {
                    *v = js::round(*v);
                }
            }
        }
    }

    fn strong_round(&self, data: &mut [f64]) {
        let [p0, pm, pp] = self.pows;
        let fix = |x: f64, pow: f64| js::round(x * pow) / pow;
        for i in (0..data.len()).rev() {
            let fixed = fix(data[i], p0);
            if fixed != data[i] {
                let rounded = fix(data[i], pm);
                data[i] = if fix((rounded - data[i]).abs(), pp) >= self.error {
                    fixed
                } else {
                    rounded
                };
            }
        }
    }
}

/// Length of `cleanupOutData(data, params)`, reusing `buf`.
fn out_len(p: &P, data: &[f64], buf: &mut String) -> usize {
    buf.clear();
    cleanup_out_data_into(
        buf,
        data,
        p.leading_zero,
        p.negative_extra_space,
        p.no_space_after_flags,
        None,
    );
    buf.len()
}

fn out_str(p: &P, data: &[f64]) -> String {
    cleanup_out_data(
        data,
        p.leading_zero,
        p.negative_extra_space,
        p.no_space_after_flags,
        None,
    )
}

fn g(d: &[f64], i: isize) -> f64 {
    if i < 0 {
        f64::NAN
    } else {
        d.get(i as usize).copied().unwrap_or(f64::NAN)
    }
}

fn get_intersection(c: [f64; 8]) -> Option<[f64; 2]> {
    let a1 = c[1] - c[3];
    let b1 = c[2] - c[0];
    let c1 = c[0] * c[3] - c[2] * c[1];
    let a2 = c[5] - c[7];
    let b2 = c[6] - c[4];
    let c2 = c[4] * c[7] - c[5] * c[6];
    let denom = a1 * b2 - a2 * b1;
    if denom == 0.0 || denom.is_nan() {
        return None;
    }
    let cross = [(b1 * c2 - b2 * c1) / denom, (a1 * c2 - a2 * c1) / -denom];
    if cross[0].is_finite() && cross[1].is_finite() {
        Some(cross)
    } else {
        None
    }
}

fn is_convex(d: &[f64]) -> bool {
    let Some(center) = get_intersection([
        0.0,
        0.0,
        g(d, 2),
        g(d, 3),
        g(d, 0),
        g(d, 1),
        g(d, 4),
        g(d, 5),
    ]) else {
        return false;
    };
    (g(d, 2) < center[0]) == (center[0] < 0.0)
        && (g(d, 3) < center[1]) == (center[1] < 0.0)
        && (g(d, 4) < center[0]) == (center[0] < g(d, 0))
        && (g(d, 5) < center[1]) == (center[1] < g(d, 1))
}

fn cubic_point(c: &[f64], t: f64) -> [f64; 2] {
    let sqr_t = t * t;
    let cub_t = sqr_t * t;
    let mt = 1.0 - t;
    let sqr_mt = mt * mt;
    [
        3.0 * sqr_mt * t * g(c, 0) + 3.0 * mt * sqr_t * g(c, 2) + cub_t * g(c, 4),
        3.0 * sqr_mt * t * g(c, 1) + 3.0 * mt * sqr_t * g(c, 3) + cub_t * g(c, 5),
    ]
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    math::hypot(a[0] - b[0], a[1] - b[1])
}

#[derive(Clone, Copy)]
struct Circle {
    center: [f64; 2],
    radius: f64,
}

fn find_circle(gs: &G, c: &[f64]) -> Option<Circle> {
    let mid = cubic_point(c, 0.5);
    let m1 = [mid[0] / 2.0, mid[1] / 2.0];
    let m2 = [(mid[0] + g(c, 4)) / 2.0, (mid[1] + g(c, 5)) / 2.0];
    let center = get_intersection([
        m1[0],
        m1[1],
        m1[0] + m1[1],
        m1[1] - m1[0],
        m2[0],
        m2[1],
        m2[0] + (m2[1] - mid[1]),
        m2[1] - (m2[0] - mid[0]),
    ])?;
    let radius = distance([0.0, 0.0], center);
    let tol = js_min(
        gs.arc_threshold * gs.error,
        gs.arc_tolerance * radius / 100.0,
    );
    if radius < 1e15
        && [0.25, 0.75]
            .iter()
            .all(|&p| (distance(cubic_point(c, p), center) - radius).abs() <= tol)
    {
        Some(Circle { center, radius })
    } else {
        None
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn is_arc(gs: &G, c: &[f64], circle: Circle) -> bool {
    let tol = js_min(
        gs.arc_threshold * gs.error,
        gs.arc_tolerance * circle.radius / 100.0,
    );
    [0.0, 0.25, 0.5, 0.75, 1.0]
        .iter()
        .all(|&p| (distance(cubic_point(c, p), circle.center) - circle.radius).abs() <= tol)
}

fn is_arc_prev(gs: &G, c: &[f64], circle: Circle) -> bool {
    is_arc(
        gs,
        c,
        Circle {
            center: [circle.center[0] + g(c, 4), circle.center[1] + g(c, 5)],
            radius: circle.radius,
        },
    )
}

fn find_arc_angle(c: &[f64], rc: Circle) -> f64 {
    let x1 = -rc.center[0];
    let y1 = -rc.center[1];
    let x2 = g(c, 4) - rc.center[0];
    let y2 = g(c, 5) - rc.center[1];
    math::acos((x1 * x2 + y1 * y2) / ((x1 * x1 + y1 * y1) * (x2 * x2 + y2 * y2)).sqrt())
}

fn is_curve_straight_line(gs: &G, d: &[f64]) -> bool {
    let mut i = d.len() as isize - 2;
    let a = -g(d, i + 1);
    let b = g(d, i);
    let dd = 1.0 / (a * a + b * b);
    if i <= 1 || !dd.is_finite() {
        return false;
    }
    loop {
        i -= 2;
        if i < 0 {
            break;
        }
        let v = a * g(d, i) + b * g(d, i + 1);
        if (v * v * dd).sqrt() > gs.error {
            return false;
        }
    }
    true
}

fn calculate_sagitta(gs: &G, d: &[f64]) -> Option<f64> {
    if g(d, 3) == 1.0 {
        return None;
    }
    let (rx, ry) = (g(d, 0), g(d, 1));
    if (rx - ry).abs() > gs.error {
        return None;
    }
    let chord = math::hypot(g(d, 5), g(d, 6));
    if chord > rx * 2.0 {
        return None;
    }
    Some(rx - (rx * rx - 0.25 * (chord * chord)).sqrt())
}

fn make_longhand(item: &mut It, data: &[f64]) {
    match item.command {
        's' => item.command = 'c',
        't' => item.command = 'q',
        _ => {}
    }
    let n = data.len() as isize;
    let a = g(data, n - 2) - g(data, n - 4);
    let b = g(data, n - 1) - g(data, n - 3);
    item.args.prepend(&[a, b]);
}

fn reflect_point(cp: Option<[f64; 2]>, base: [f64; 2]) -> [f64; 2] {
    let cp = cp.unwrap_or([f64::NAN, f64::NAN]);
    [2.0 * base[0] - cp[0], 2.0 * base[1] - cp[1]]
}

fn stringify(gs: &G, p: &P, items: &[&It]) -> String {
    let mut s = String::new();
    for it in items {
        s.push(it.command);
        let mut a = it.args.clone();
        gs.round_data(&mut a);
        s.push_str(&out_str(p, &a));
    }
    s
}

fn convert_to_relative(items: &mut [It]) {
    let mut start = [0.0, 0.0];
    let mut cursor = [0.0, 0.0];
    let mut prev_coords = [0.0, 0.0];
    for (i, it) in items.iter_mut().enumerate() {
        let mut command = it.command;
        let args = &mut it.args;
        let ga = |a: &Args, k: usize| a.get(k).copied().unwrap_or(f64::NAN);
        match command {
            'm' => {
                cursor[0] += ga(args, 0);
                cursor[1] += ga(args, 1);
                start = cursor;
            }
            'M' => {
                if i != 0 {
                    command = 'm';
                }
                args[0] -= cursor[0];
                args[1] -= cursor[1];
                cursor[0] += args[0];
                cursor[1] += args[1];
                start = cursor;
            }
            'l' => {
                cursor[0] += args[0];
                cursor[1] += args[1];
            }
            'L' => {
                command = 'l';
                args[0] -= cursor[0];
                args[1] -= cursor[1];
                cursor[0] += args[0];
                cursor[1] += args[1];
            }
            'h' => cursor[0] += args[0],
            'H' => {
                command = 'h';
                args[0] -= cursor[0];
                cursor[0] += args[0];
            }
            'v' => cursor[1] += args[0],
            'V' => {
                command = 'v';
                args[0] -= cursor[1];
                cursor[1] += args[0];
            }
            'c' => {
                cursor[0] += args[4];
                cursor[1] += args[5];
            }
            'C' => {
                command = 'c';
                for k in 0..6 {
                    args[k] -= cursor[k % 2];
                }
                cursor[0] += args[4];
                cursor[1] += args[5];
            }
            's' => {
                cursor[0] += args[2];
                cursor[1] += args[3];
            }
            'S' => {
                command = 's';
                for k in 0..4 {
                    args[k] -= cursor[k % 2];
                }
                cursor[0] += args[2];
                cursor[1] += args[3];
            }
            'q' => {
                cursor[0] += args[2];
                cursor[1] += args[3];
            }
            'Q' => {
                command = 'q';
                for k in 0..4 {
                    args[k] -= cursor[k % 2];
                }
                cursor[0] += args[2];
                cursor[1] += args[3];
            }
            't' => {
                cursor[0] += args[0];
                cursor[1] += args[1];
            }
            'T' => {
                command = 't';
                args[0] -= cursor[0];
                args[1] -= cursor[1];
                cursor[0] += args[0];
                cursor[1] += args[1];
            }
            'a' => {
                cursor[0] += args[5];
                cursor[1] += args[6];
            }
            'A' => {
                command = 'a';
                args[5] -= cursor[0];
                args[6] -= cursor[1];
                cursor[0] += args[5];
                cursor[1] += args[6];
            }
            'Z' | 'z' => cursor = start,
            _ => {}
        }
        it.command = command;
        it.base = prev_coords;
        it.coords = cursor;
        prev_coords = it.coords;
    }
}

struct Ctx {
    is_safe_to_use_z: bool,
    maybe_has_stroke: bool,
    maybe_has_linecap: bool,
    has_marker_mid: bool,
}

impl Ctx {
    fn is_safe_to_remove(&self, first_draw: bool, safe_if_not_first: bool) -> bool {
        if !self.maybe_has_stroke {
            return true;
        }
        if first_draw {
            !self.maybe_has_linecap
        } else {
            safe_if_not_first
        }
    }
}

fn filters(gs: &G, p: &P, ctx: &Ctx, items: &mut Vec<It>, mut path: Vec<usize>) -> Vec<usize> {
    let mut rel = [0.0f64, 0.0];
    let mut path_base = [0.0f64, 0.0];
    let mut prev: Option<usize> = None;
    let mut prev_q: Option<[f64; 2]> = None;
    let mut result = Vec::new();
    let len0 = path.len();
    let pcmd = |items: &Vec<It>, prev: Option<usize>| prev.map_or('\0', |i| items[i].command);
    let is_z = |c: char| c == 'Z' || c == 'z';
    for index in 0..len0 {
        if index >= path.len() {
            continue;
        }
        let it = path[index];
        let q_control = prev_q;
        let mut command = items[it].command;
        let mut data = items[it].args.clone();
        let mut next: Option<usize> = path.get(index + 1).copied();
        let prev_command = pcmd(items, prev);

        if !is_z(command) {
            let mut sdata = data.clone();
            if command == 's' {
                let pdata = prev.map(|i| items[i].args.clone()).unwrap_or_default();
                let n = pdata.len() as isize;
                sdata = Args::from_slice(&[0.0, 0.0]);
                for &x in data.iter() {
                    sdata.push(x);
                }
                sdata[0] = g(&pdata, n - 2) - g(&pdata, n - 4);
                sdata[1] = g(&pdata, n - 1) - g(&pdata, n - 3);
            }
            let circle =
                if p.make_arcs.is_some() && (command == 'c' || command == 's') && is_convex(&sdata)
                {
                    find_circle(gs, &sdata)
                } else {
                    None
                };
            if let Some(circle) = circle {
                let mut r = [circle.radius];
                gs.round_data(&mut r);
                let r = r[0];
                let mut angle = find_arc_angle(&sdata, circle);
                let sweep = if g(&sdata, 5) * g(&sdata, 0) - g(&sdata, 4) * g(&sdata, 1) > 0.0 {
                    1.0
                } else {
                    0.0
                };
                let base = items[it].base;
                let coords = items[it].coords;
                items.push(It {
                    command: 'a',
                    args: Args::from_slice(&[r, r, 0.0, 0.0, sweep, g(&sdata, 4), g(&sdata, 5)]),
                    coords,
                    base,
                    sdata: None,
                });
                let mut arc = items.len() - 1;
                let mut output = vec![arc];
                let mut rel_circle = Circle {
                    center: [
                        circle.center[0] - g(&sdata, 4),
                        circle.center[1] - g(&sdata, 5),
                    ],
                    radius: circle.radius,
                };
                let mut arc_curves = vec![it];
                let mut has_prev = 0usize;
                let mut suffix = String::new();
                if let Some(pi) = prev {
                    let pv = &items[pi];
                    let ok = (pv.command == 'c'
                        && is_convex(&pv.args)
                        && is_arc_prev(gs, &pv.args, circle))
                        || (pv.command == 'a'
                            && pv
                                .sdata
                                .as_ref()
                                .is_some_and(|sd| is_arc_prev(gs, sd, circle)));
                    if ok {
                        arc_curves.insert(0, pi);
                        let pbase = items[pi].base;
                        items[arc].base = pbase;
                        items[arc].args[5] = items[arc].coords[0] - pbase[0];
                        items[arc].args[6] = items[arc].coords[1] - pbase[1];
                        let prev_data = if items[pi].command == 'a' {
                            items[pi].sdata.clone().unwrap()
                        } else {
                            items[pi].args.clone()
                        };
                        let prev_angle = find_arc_angle(
                            &prev_data,
                            Circle {
                                center: [
                                    g(&prev_data, 4) + circle.center[0],
                                    g(&prev_data, 5) + circle.center[1],
                                ],
                                radius: circle.radius,
                            },
                        );
                        angle += prev_angle;
                        if angle > PI {
                            items[arc].args[3] = 1.0;
                        }
                        has_prev = 1;
                    }
                }
                let mut j = index;
                loop {
                    j += 1;
                    next = path.get(j).copied();
                    let Some(nx) = next else { break };
                    if items[nx].command != 'c' && items[nx].command != 's' {
                        break;
                    }
                    let mut next_data = items[nx].args.clone();
                    if items[nx].command == 's' {
                        let mut nl = It {
                            command: 's',
                            args: items[nx].args.clone(),
                            base: [0.0; 2],
                            coords: [0.0; 2],
                            sdata: None,
                        };
                        let pj = items[path[j - 1]].args.clone();
                        make_longhand(&mut nl, &pj);
                        next_data = nl.args.clone();
                        nl.args = Args::from_slice(&next_data[..2.min(next_data.len())]);
                        suffix = stringify(gs, p, &[&nl]);
                    }
                    if is_convex(&next_data) && is_arc(gs, &next_data, rel_circle) {
                        angle += find_arc_angle(&next_data, rel_circle);
                        if angle - 2.0 * PI > 1e-3 {
                            break;
                        }
                        if angle > PI {
                            items[arc].args[3] = 1.0;
                        }
                        arc_curves.push(nx);
                        if 2.0 * PI - angle > 1e-3 {
                            let nc = items[nx].coords;
                            items[arc].coords = nc;
                            items[arc].args[5] = nc[0] - items[arc].base[0];
                            items[arc].args[6] = nc[1] - items[arc].base[1];
                        } else {
                            items[arc].args[5] = 2.0 * (rel_circle.center[0] - g(&next_data, 4));
                            items[arc].args[6] = 2.0 * (rel_circle.center[1] - g(&next_data, 5));
                            let ac = [
                                items[arc].base[0] + items[arc].args[5],
                                items[arc].base[1] + items[arc].args[6],
                            ];
                            items[arc].coords = ac;
                            let nc = items[nx].coords;
                            items.push(It {
                                command: 'a',
                                args: Args::from_slice(&[
                                    r,
                                    r,
                                    0.0,
                                    0.0,
                                    sweep,
                                    nc[0] - ac[0],
                                    nc[1] - ac[1],
                                ]),
                                coords: nc,
                                base: ac,
                                sdata: None,
                            });
                            arc = items.len() - 1;
                            output.push(arc);
                            j += 1;
                            break;
                        }
                        rel_circle.center[0] -= g(&next_data, 4);
                        rel_circle.center[1] -= g(&next_data, 5);
                    } else {
                        break;
                    }
                }
                let out_refs: Vec<&It> = output.iter().map(|&i| &items[i]).collect();
                let curve_refs: Vec<&It> = arc_curves.iter().map(|&i| &items[i]).collect();
                let a_str = stringify(gs, p, &out_refs) + &suffix;
                let c_str = stringify(gs, p, &curve_refs);
                if a_str.len() < c_str.len() {
                    if let Some(&pj) = path.get(j)
                        && items[pj].command == 's'
                    {
                        let d = items[path[j - 1]].args.clone();
                        make_longhand(&mut items[pj], &d);
                    }
                    if has_prev == 1 {
                        let prev_arc = output.remove(0);
                        let mut pa = items[prev_arc].args.clone();
                        gs.round_data(&mut pa);
                        items[prev_arc].args = pa.clone();
                        let pi = prev.unwrap();
                        let pargs = items[pi].args.clone();
                        let pn = pargs.len() as isize;
                        rel[0] += pa[5] - g(&pargs, pn - 2);
                        rel[1] += pa[6] - g(&pargs, pn - 1);
                        items[pi].command = 'a';
                        items[pi].args = pa;
                        let pc = items[prev_arc].coords;
                        items[pi].coords = pc;
                        items[it].base = pc;
                    }
                    let arc_opt = if output.is_empty() {
                        None
                    } else {
                        Some(output.remove(0))
                    };
                    if arc_curves.len() == 1 {
                        items[it].sdata = Some(sdata.clone());
                    } else if arc_curves.len() - 1 - has_prev > 0 {
                        let n = arc_curves.len() - 1 - has_prev;
                        let end = (index + 1 + n).min(path.len());
                        path.splice(index + 1..end, output.iter().copied());
                    }
                    let Some(a) = arc_opt else { continue };
                    command = 'a';
                    data = items[a].args.clone();
                    items[it].coords = items[a].coords;
                }
            }

            let base = items[it].base;
            if gs.precision.is_some() {
                match command {
                    'm' | 'l' | 't' | 'q' | 's' | 'c' => {
                        for i in (0..data.len()).rev() {
                            data[i] += base[i % 2] - rel[i % 2];
                        }
                    }
                    'h' => data[0] += base[0] - rel[0],
                    'v' => data[0] += base[1] - rel[1],
                    'a' => {
                        data[5] += base[0] - rel[0];
                        data[6] += base[1] - rel[1];
                    }
                    _ => {}
                }
                gs.round_data(&mut data);
                let n = data.len() as isize;
                if command == 'h' {
                    rel[0] += data[0];
                } else if command == 'v' {
                    rel[1] += data[0];
                } else {
                    rel[0] += g(&data, n - 2);
                    rel[1] += g(&data, n - 1);
                }
                gs.round_data(&mut rel);
                if command == 'M' || command == 'm' {
                    path_base = rel;
                }
            }

            let sagitta = if command == 'a' {
                calculate_sagitta(gs, &data)
            } else {
                None
            };
            if p.smart_arc_rounding
                && let (Some(sag), Some(prec)) = (sagitta, gs.precision.filter(|v| *v != 0.0))
            {
                let mut pn = prec as i32;
                while pn >= 0 {
                    let radius = js::svgo_to_fixed(data[0], pn);
                    let mut nd = Args::from_slice(&[radius, radius]);
                    for &x in &data[2.min(data.len())..] {
                        nd.push(x);
                    }
                    let sn = calculate_sagitta(gs, &nd).unwrap_or(f64::NAN);
                    if (sag - sn).abs() < gs.error {
                        data[0] = radius;
                        data[1] = radius;
                    } else {
                        break;
                    }
                    pn -= 1;
                }
            }

            let item_coords = items[it].coords;
            if p.straight_curves {
                if (command == 'c' && is_curve_straight_line(gs, &data))
                    || (command == 's' && is_curve_straight_line(gs, &sdata))
                {
                    if let Some(nx) = next
                        && items[nx].command == 's'
                    {
                        make_longhand(&mut items[nx], &data);
                    }
                    command = 'l';
                    data.keep_last(2);
                } else if (command == 'q' && is_curve_straight_line(gs, &data))
                    || (command == 't' && prev_command != 'q' && prev_command != 't')
                {
                    if let Some(nx) = next {
                        if command == 'q' && items[nx].command == 't' {
                            make_longhand(&mut items[nx], &data);
                        }
                        if command == 't' && items[nx].command == 't' {
                            items[nx].command = 'q';
                            let a = (2.0 * item_coords[0] - base[0]) - item_coords[0];
                            let b = (2.0 * item_coords[1] - base[1]) - item_coords[1];
                            items[nx].args.prepend(&[a, b]);
                        }
                    }
                    command = 'l';
                    data.keep_last(2);
                } else if command == 'a'
                    && (g(&data, 0) == 0.0
                        || g(&data, 1) == 0.0
                        || sagitta.is_some_and(|s| s < gs.error))
                {
                    command = 'l';
                    data.keep_last(2);
                }
            }

            if p.convert_to_q && command == 'c' {
                let x1 = 0.75 * (base[0] + data[0]) - 0.25 * base[0];
                let x2 = 0.75 * (base[0] + data[2]) - 0.25 * (base[0] + data[4]);
                if (x1 - x2).abs() < gs.error * 2.0 {
                    let y1 = 0.75 * (base[1] + data[1]) - 0.25 * base[1];
                    let y2 = 0.75 * (base[1] + data[3]) - 0.25 * (base[1] + data[5]);
                    if (y1 - y2).abs() < gs.error * 2.0 {
                        let mut nd = Args::from_slice(&[x1 + x2 - base[0], y1 + y2 - base[1]]);
                        for &x in &data[4.min(data.len())..] {
                            nd.push(x);
                        }
                        gs.round_data(&mut nd);
                        let mut buf = String::new();
                        let ol = out_len(p, &data, &mut buf);
                        let nl = out_len(p, &nd, &mut buf);
                        if nl < ol {
                            command = 'q';
                            data = nd;
                            if let Some(nx) = next
                                && items[nx].command == 's'
                            {
                                make_longhand(&mut items[nx], &data);
                            }
                        }
                    }
                }
            }

            if p.line_shorthands && command == 'l' {
                if g(&data, 1) == 0.0 {
                    command = 'h';
                    data.pop();
                } else if g(&data, 0) == 0.0 {
                    command = 'v';
                    data.drop_front(1);
                }
            }

            if p.collapse_repeated
                && !ctx.has_marker_mid
                && matches!(command, 'm' | 'h' | 'v')
                && prev_command != '\0'
                && command == prev_command.to_ascii_lowercase()
            {
                let pi = prev.unwrap();
                let hv = command == 'h' || command == 'v';
                if !hv || (g(&items[pi].args, 0) >= 0.0) == (g(&data, 0) >= 0.0) {
                    items[pi].args[0] += data[0];
                    if !hv {
                        items[pi].args[1] += data[1];
                    }
                    items[pi].coords = items[it].coords;
                    path[index] = pi;
                    continue;
                }
            }

            if p.curve_smooth_shorthands && prev_command != '\0' {
                let pa = prev.map(|i| items[i].args.clone()).unwrap_or_default();
                let e = gs.error;
                let gp = |k: isize| g(&pa, k);
                if command == 'c' {
                    if (prev_command == 'c'
                        && (data[0] - -(gp(2) - gp(4))).abs() < e
                        && (data[1] - -(gp(3) - gp(5))).abs() < e)
                        || (prev_command == 's'
                            && (data[0] - -(gp(0) - gp(2))).abs() < e
                            && (data[1] - -(gp(1) - gp(3))).abs() < e)
                        || (prev_command != 'c'
                            && prev_command != 's'
                            && data[0].abs() < e
                            && data[1].abs() < e)
                    {
                        command = 's';
                        data.drop_front(2);
                    }
                } else if command == 'q' {
                    if prev_command == 'q'
                        && (data[0] - (gp(2) - gp(0))).abs() < e
                        && (data[1] - (gp(3) - gp(1))).abs() < e
                    {
                        command = 't';
                        data.drop_front(2);
                    } else if prev_command == 't' {
                        let pred = reflect_point(q_control, base);
                        let real = [data[0] + base[0], data[1] + base[1]];
                        if (pred[0] - real[0]).abs() < e && (pred[1] - real[1]).abs() < e {
                            command = 't';
                            data.drop_front(2);
                        }
                    }
                }
            }

            if p.remove_useless
                && ctx.is_safe_to_remove(prev_command == 'm' || prev_command == 'M', true)
            {
                if matches!(command, 'l' | 'h' | 'v' | 'q' | 't' | 'c' | 's')
                    && data.iter().all(|&v| v == 0.0)
                {
                    if let Some(pi) = prev {
                        path[index] = pi;
                    }
                    continue;
                }
                if command == 'a' && g(&data, 5) == 0.0 && g(&data, 6) == 0.0 {
                    if let Some(pi) = prev {
                        path[index] = pi;
                    }
                    continue;
                }
            }

            if p.convert_to_z
                && (ctx.is_safe_to_use_z || next.is_some_and(|n| is_z(items[n].command)))
                && matches!(command, 'l' | 'h' | 'v')
            {
                let c = items[it].coords;
                if (path_base[0] - c[0]).abs() < gs.error && (path_base[1] - c[1]).abs() < gs.error
                {
                    command = 'z';
                    data = Args::new();
                }
            }
            items[it].command = command;
            items[it].args = data.clone();
        } else {
            rel = path_base;
            if is_z(prev_command) {
                continue;
            }
        }

        let ib = items[it].base;
        let ic = items[it].coords;
        if is_z(command)
            && p.remove_useless
            && ctx.is_safe_to_remove(
                prev_command == 'm' || prev_command == 'M',
                ctx.is_safe_to_use_z,
            )
            && (ib[0] - ic[0]).abs() < gs.error / 10.0
            && (ib[1] - ic[1]).abs() < gs.error / 10.0
        {
            continue;
        }
        if command == 'q' {
            prev_q = Some([data[0] + ib[0], data[1] + ib[1]]);
        } else if command == 't' {
            prev_q = Some(if q_control.is_some() {
                reflect_point(q_control, ib)
            } else {
                ic
            });
        } else {
            prev_q = None;
        }
        prev = Some(it);
        result.push(it);
    }
    result
}

fn convert_to_mixed(gs: &G, p: &P, items: &mut [It], path: Vec<usize>) -> Vec<usize> {
    let Some(&first) = path.first() else {
        return path;
    };
    let (mut buf_a, mut buf_r) = (String::new(), String::new());
    let mut prev = first;
    for (index, &it) in path.iter().enumerate() {
        if index == 0 {
            continue;
        }
        let command = items[it].command;
        if command == 'Z' || command == 'z' {
            prev = it;
            continue;
        }
        let data = items[it].args.clone();
        let base = items[it].base;
        let mut adata = data.clone();
        let mut rdata = data.clone();
        match command {
            'm' | 'l' | 't' | 'q' | 's' | 'c' => {
                for i in (0..adata.len()).rev() {
                    adata[i] += base[i % 2];
                }
            }
            'h' => adata[0] += base[0],
            'v' => adata[0] += base[1],
            'a' => {
                adata[5] += base[0];
                adata[6] += base[1];
            }
            _ => {}
        }
        gs.round_data(&mut adata);
        gs.round_data(&mut rdata);
        let abs_len = out_len(p, &adata, &mut buf_a);
        let rel_len = out_len(p, &rdata, &mut buf_r);
        let pc = items[prev].command;
        let pargs = &items[prev].args;
        let last = g(pargs, pargs.len() as isize - 1);
        if p.force_absolute_path
            || (abs_len < rel_len
                && !(p.negative_extra_space
                    && command == pc
                    && (pc as u32) > 96
                    && abs_len + 1 == rel_len
                    && (data[0] < 0.0
                        || (data[0].floor() == 0.0
                            && !js::is_integer(data[0])
                            && last % 1.0 != 0.0
                            && !(last % 1.0).is_nan()))))
        {
            items[it].command = command.to_ascii_uppercase();
            items[it].args = adata;
        }
        prev = it;
    }
    path
}

// ---------------- applyTransforms ----------------

fn replace_numbers(s: &str, f: impl Fn(f64) -> String) -> String {
    let nums = super::convert_shape_to_path::scan_numbers(s);
    let mut out = String::new();
    let mut last = 0;
    for n in nums {
        let start = n.as_ptr() as usize - s.as_ptr() as usize;
        out.push_str(&s[last..start]);
        out.push_str(&f(js::to_number(n)));
        last = start + n.len();
    }
    out.push_str(&s[last..]);
    out
}

struct ApplyTransforms {
    ss: Stylesheet,
    transform_precision: f64,
    stroked: bool,
}

impl Visitor for ApplyTransforms {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, _p: NodeId) -> bool {
        if !doc.is_element(node) || !doc.has_attr(node, "d") || doc.has_attr(node, "id") {
            return false;
        }
        let t = doc.attr(node, "transform");
        if t.is_none_or(|t| t.is_empty())
            || doc.has_attr(node, "style")
            || doc
                .attrs(node)
                .iter()
                .any(|(n, v)| REFERENCES_PROPS.contains(&n) && includes_url_reference(v))
        {
            return false;
        }
        let transform = t.unwrap().to_string();
        let cs = compute_style(doc, &self.ss, node);
        if let Some(ts) = cs.get("transform")
            && let Computed::Static(v) = &ts.value
            && *v != transform
        {
            return false;
        }
        let mut matrix = transforms_multiply(&transform2js(&transform)).data;
        matrix.resize(6.max(matrix.len()), f64::NAN);
        let m = |i: usize| matrix.get(i).copied().unwrap_or(f64::NAN);
        let stroke = cs.static_value("stroke").map(String::from);
        let stroke_width = cs.static_value("stroke-width").map(String::from);
        if cs
            .get("stroke")
            .is_some_and(|c| c.value == Computed::Dynamic)
            || cs
                .get("stroke-width")
                .is_some_and(|c| c.value == Computed::Dynamic)
        {
            return false;
        }
        let scale = js::to_number(&js::to_fixed(
            math::hypot(m(0), m(1)),
            self.transform_precision as usize,
        ));
        if let Some(stroke) = stroke.as_ref().filter(|s| !s.is_empty() && *s != "none") {
            let _ = stroke;
            if !self.stroked {
                return false;
            }
            if (m(0) != m(3) || m(1) != -m(2)) && (m(0) != -m(3) || m(1) != m(2)) {
                return false;
            }
            if scale != 1.0 && doc.attr(node, "vector-effect") != Some("non-scaling-stroke") {
                let sc = |v: &str| replace_numbers(js::trim(v), |n| remove_leading_zero(n * scale));
                let sw = stroke_width
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "1".into());
                doc.set_attr(node, "stroke-width", sc(&sw));
                for a in ["stroke-dashoffset", "stroke-dasharray"] {
                    if let Some(v) = doc.attr(node, a).map(String::from) {
                        doc.set_attr(node, a, sc(&v));
                    }
                }
            }
        }
        let mut pd = take_path(doc, node);
        apply_matrix(&mut pd, &matrix);
        put_path(doc, node, pd);
        doc.remove_attr(node, "transform");
        false
    }
}

fn apply_matrix(pd: &mut [PathItem], m: &[f64]) {
    let abs = |x: f64, y: f64| [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
    let relp = |x: f64, y: f64| [m[0] * x + m[2] * y, m[1] * x + m[3] * y];
    let mut start = [0.0, 0.0];
    let mut cursor = [0.0, 0.0];
    for item in pd.iter_mut() {
        let mut command = item.command;
        let mut args = std::mem::take(&mut item.args);
        if command == 'M' {
            cursor = [args[0], args[1]];
            start = cursor;
            let p = abs(args[0], args[1]);
            args[0] = p[0];
            args[1] = p[1];
        }
        if command == 'm' {
            cursor[0] += args[0];
            cursor[1] += args[1];
            start = cursor;
            let p = relp(args[0], args[1]);
            args[0] = p[0];
            args[1] = p[1];
        }
        if command == 'H' {
            command = 'L';
            args = Args::from_slice(&[args[0], cursor[1]]);
        }
        if command == 'h' {
            command = 'l';
            args = Args::from_slice(&[args[0], 0.0]);
        }
        if command == 'V' {
            command = 'L';
            args = Args::from_slice(&[cursor[0], args[0]]);
        }
        if command == 'v' {
            command = 'l';
            args = Args::from_slice(&[0.0, args[0]]);
        }
        if command == 'L' {
            cursor = [args[0], args[1]];
            let p = abs(args[0], args[1]);
            args[0] = p[0];
            args[1] = p[1];
        }
        if command == 'l' {
            cursor[0] += args[0];
            cursor[1] += args[1];
            let p = relp(args[0], args[1]);
            args[0] = p[0];
            args[1] = p[1];
        }
        let pairs = |args: &mut Args, n: usize, f: &dyn Fn(f64, f64) -> [f64; 2]| {
            for k in 0..n {
                let p = f(args[2 * k], args[2 * k + 1]);
                args[2 * k] = p[0];
                args[2 * k + 1] = p[1];
            }
        };
        match command {
            'C' => {
                cursor = [args[4], args[5]];
                pairs(&mut args, 3, &abs);
            }
            'c' => {
                cursor[0] += args[4];
                cursor[1] += args[5];
                pairs(&mut args, 3, &relp);
            }
            'S' | 'Q' => {
                cursor = [args[2], args[3]];
                pairs(&mut args, 2, &abs);
            }
            's' | 'q' => {
                cursor[0] += args[2];
                cursor[1] += args[3];
                pairs(&mut args, 2, &relp);
            }
            'T' => {
                cursor = [args[0], args[1]];
                pairs(&mut args, 1, &abs);
            }
            't' => {
                cursor[0] += args[0];
                cursor[1] += args[1];
                pairs(&mut args, 1, &relp);
            }
            'A' | 'a' => {
                if command == 'A' {
                    transform_arc(cursor, &mut args, m);
                    cursor = [args[5], args[6]];
                } else {
                    transform_arc([0.0, 0.0], &mut args, m);
                    cursor[0] += args[5];
                    cursor[1] += args[6];
                }
                if args[2].abs() > 80.0 {
                    let a = args[0];
                    let rotation = args[2];
                    args[0] = args[1];
                    args[1] = a;
                    args[2] = rotation + if rotation > 0.0 { -90.0 } else { 90.0 };
                }
                let p = if command == 'A' {
                    abs(args[5], args[6])
                } else {
                    relp(args[5], args[6])
                };
                args[5] = p[0];
                args[6] = p[1];
            }
            'z' | 'Z' => cursor = start,
            _ => {}
        }
        item.command = command;
        item.args = args;
    }
}

// ---------------- plugin ----------------

struct V {
    ss: Stylesheet,
    p: P,
    g: G,
}

impl Visitor for V {
    fn enter(&mut self, doc: &mut Doc, node: NodeId, _parent: NodeId) -> bool {
        if !doc.is_element(node)
            || !PATH_ELEMS.contains(&doc.name(node))
            || !doc.has_attr(node, "d")
        {
            return false;
        }
        let cs = compute_style(doc, &self.ss, node);
        let has_marker_mid = cs.get("marker-mid").is_some();
        let maybe_has_stroke = cs
            .get("stroke")
            .is_some_and(|c| c.value != Computed::Static("none".into()));
        let maybe_has_linecap = cs
            .get("stroke-linecap")
            .is_some_and(|c| c.value != Computed::Static("butt".into()));
        let is_safe_to_use_z = if maybe_has_stroke {
            cs.static_value("stroke-linecap") == Some("round")
                && cs.static_value("stroke-linejoin") == Some("round")
        } else {
            true
        };
        let ctx = Ctx {
            is_safe_to_use_z,
            maybe_has_stroke,
            maybe_has_linecap,
            has_marker_mid,
        };
        let data = take_path(doc, node);
        if data.is_empty() {
            put_path(doc, node, data);
            return false;
        }
        let includes_vertices = data.iter().any(|i| i.command != 'm' && i.command != 'M');
        let mut items: Vec<It> = data
            .into_iter()
            .map(|d| It {
                command: d.command,
                args: d.args,
                base: [0.0; 2],
                coords: [0.0; 2],
                sdata: None,
            })
            .collect();
        convert_to_relative(&mut items);
        let path: Vec<usize> = (0..items.len()).collect();
        let mut path = filters(&self.g, &self.p, &ctx, &mut items, path);
        if self.p.utilize_absolute {
            path = convert_to_mixed(&self.g, &self.p, &mut items, path);
        }
        let has_marker = doc.has_attr(node, "marker-start") || doc.has_attr(node, "marker-end");
        let mut out: Vec<PathItem> = path
            .iter()
            .map(|&i| PathItem {
                command: items[i].command,
                args: items[i].args.clone(),
            })
            .collect();
        if has_marker
            && includes_vertices
            && out.iter().all(|i| i.command == 'm' || i.command == 'M')
        {
            out.push(PathItem {
                command: 'z',
                args: Args::new(),
            });
        }
        // `floatPrecision: false` still rounds in stringifyPathData (10 ** false === 1)
        js2path(
            doc,
            node,
            out,
            Some(self.p.float_precision.map_or(0, |v| v as i32)),
            self.p.no_space_after_flags,
        );
        false
    }
}

pub fn convert_path_data(doc: &mut Doc, params: &Params) {
    let float_precision = match params.get("floatPrecision") {
        Some(Json::Bool(false)) => None,
        Some(Json::Num(n)) => Some(*n),
        _ => Some(3.0),
    };
    let make_arcs = match params.get("makeArcs") {
        None => Some((2.5, 0.5)),
        Some(Json::Obj(_)) => {
            let o = params.get("makeArcs").unwrap();
            Some((
                o.get("threshold")
                    .and_then(Json::as_f64)
                    .unwrap_or(f64::NAN),
                o.get("tolerance")
                    .and_then(Json::as_f64)
                    .unwrap_or(f64::NAN),
            ))
        }
        Some(v) if !v.truthy() => None,
        Some(_) => Some((2.5, 0.5)),
    };
    let p = P {
        make_arcs,
        straight_curves: params.bool("straightCurves", true),
        convert_to_q: params.bool("convertToQ", true),
        line_shorthands: params.bool("lineShorthands", true),
        convert_to_z: params.bool("convertToZ", true),
        curve_smooth_shorthands: params.bool("curveSmoothShorthands", true),
        float_precision,
        smart_arc_rounding: params.bool("smartArcRounding", true),
        remove_useless: params.bool("removeUseless", true),
        collapse_repeated: params.bool("collapseRepeated", true),
        utilize_absolute: params.bool("utilizeAbsolute", true),
        leading_zero: params.bool("leadingZero", true),
        negative_extra_space: params.bool("negativeExtraSpace", true),
        no_space_after_flags: params.bool("noSpaceAfterFlags", false),
        force_absolute_path: params.bool("forceAbsolutePath", false),
    };
    let transform_precision = params.num("transformPrecision").unwrap_or(5.0);
    if params.bool("applyTransforms", true) {
        let ss = collect_stylesheet(doc);
        visit(
            doc,
            &mut ApplyTransforms {
                ss,
                transform_precision,
                stroked: params.bool("applyTransformsStroked", true),
            },
        );
    }
    let ss = collect_stylesheet(doc);
    let error = match float_precision {
        Some(pr) => js::round_fixed(0.1f64.powi(pr as i32), pr as usize),
        None => 1e-2,
    };
    let (arc_threshold, arc_tolerance) = make_arcs.unwrap_or((2.5, 0.5));
    let pi = float_precision.unwrap_or(0.0) as i32;
    let g = G {
        pows: [10f64.powi(pi), 10f64.powi(pi - 1), 10f64.powi(pi + 1)],
        precision: float_precision,
        error,
        arc_threshold,
        arc_tolerance,
    };
    visit(doc, &mut V { ss, p, g });
}
