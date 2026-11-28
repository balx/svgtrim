//! Port of svgo's lib/path.js: path data parsing and stringification.

use crate::js;
use crate::tools::push_num;

#[derive(Clone, Debug, PartialEq)]
pub struct PathItem {
    pub command: char,
    pub args: Args,
}

/// Arguments of one path command: inline for the usual <= 8 values, on the
/// heap otherwise (a `z` can absorb any number of trailing numbers, as svgo's
/// parser shares the args array with the pushed `z` item).
#[derive(Clone, PartialEq, Default)]
pub struct Args {
    v: [f64; 8],
    /// inline length, or `HEAP` when `heap` holds the values
    n: u8,
    heap: Vec<f64>,
}

const HEAP: u8 = u8::MAX;

impl Args {
    pub fn new() -> Args {
        Args::default()
    }
    pub fn from_slice(s: &[f64]) -> Args {
        let mut a = Args::new();
        if s.len() <= 8 {
            a.v[..s.len()].copy_from_slice(s);
            a.n = s.len() as u8;
        } else {
            a.heap = s.to_vec();
            a.n = HEAP;
        }
        a
    }
    pub fn push(&mut self, x: f64) {
        match self.n {
            HEAP => self.heap.push(x),
            8 => {
                self.heap = self.v.to_vec();
                self.heap.push(x);
                self.n = HEAP;
            }
            n => {
                self.v[n as usize] = x;
                self.n += 1;
            }
        }
    }
    pub fn pop(&mut self) -> Option<f64> {
        match self.n {
            0 => None,
            HEAP => self.heap.pop(),
            n => {
                self.n = n - 1;
                Some(self.v[n as usize - 1])
            }
        }
    }
    /// `args.unshift(...front)`
    pub fn prepend(&mut self, front: &[f64]) {
        let mut v = front.to_vec();
        v.extend_from_slice(self);
        *self = Args::from_slice(&v);
    }
    /// `args.slice(k)` in place
    pub fn drop_front(&mut self, k: usize) {
        *self = Args::from_slice(&self[k.min(self.len())..]);
    }
    /// `args.slice(-k)` in place
    pub fn keep_last(&mut self, k: usize) {
        *self = Args::from_slice(&self[self.len().saturating_sub(k)..]);
    }
}

impl std::ops::Deref for Args {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        if self.n == HEAP {
            &self.heap
        } else {
            &self.v[..self.n as usize]
        }
    }
}

impl std::ops::DerefMut for Args {
    fn deref_mut(&mut self) -> &mut [f64] {
        if self.n == HEAP {
            &mut self.heap
        } else {
            &mut self.v[..self.n as usize]
        }
    }
}

impl std::fmt::Debug for Args {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

fn args_count(c: char) -> Option<usize> {
    Some(match c {
        'M' | 'm' | 'L' | 'l' | 'T' | 't' => 2,
        'Z' | 'z' => 0,
        'H' | 'h' | 'V' | 'v' => 1,
        'C' | 'c' => 6,
        'S' | 's' | 'Q' | 'q' => 4,
        'A' | 'a' => 7,
        _ => return None,
    })
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// Returns (index of last consumed char, number).
fn read_number(s: &[u8], cursor: usize) -> (usize, Option<f64>) {
    #[derive(PartialEq, Clone, Copy)]
    enum St {
        None,
        Sign,
        Whole,
        DecimalPoint,
        Decimal,
        E,
        ExponentSign,
        Exponent,
    }
    let mut i = cursor;
    let mut state = St::None;
    while i < s.len() {
        let c = s[i];
        if c == b'+' || c == b'-' {
            if state == St::None {
                state = St::Sign;
                i += 1;
                continue;
            }
            if state == St::E {
                state = St::ExponentSign;
                i += 1;
                continue;
            }
        }
        if c.is_ascii_digit() {
            match state {
                St::None | St::Sign | St::Whole => {
                    state = St::Whole;
                    i += 1;
                    continue;
                }
                St::DecimalPoint | St::Decimal => {
                    state = St::Decimal;
                    i += 1;
                    continue;
                }
                St::E | St::ExponentSign | St::Exponent => {
                    state = St::Exponent;
                    i += 1;
                    continue;
                }
            }
        }
        if c == b'.' && matches!(state, St::None | St::Sign | St::Whole) {
            state = St::DecimalPoint;
            i += 1;
            continue;
        }
        if (c == b'E' || c == b'e') && matches!(state, St::Whole | St::DecimalPoint | St::Decimal) {
            state = St::E;
            i += 1;
            continue;
        }
        break;
    }
    // parseFloat semantics: an unfinished exponent ("1e", "1e-") is ignored
    let end = match state {
        St::E => i - 1,
        St::ExponentSign => i - 2,
        _ => i,
    };
    if let Some(n) = fast_decimal(&s[cursor..end]) {
        return (i - 1, Some(n));
    }
    let value = std::str::from_utf8(&s[cursor..end]).unwrap();
    let n = match state {
        St::Whole | St::Decimal | St::Exponent | St::E | St::ExponentSign => value
            .parse::<f64>()
            .unwrap_or_else(|_| js::parse_float(value)),
        _ => js::parse_float(value),
    };
    if n.is_nan() {
        (cursor, None)
    } else {
        (i - 1, Some(n))
    }
}

/// Exact fast path for plain decimals (no exponent, <= 15 significant
/// digits): m / 10^k with exact m and 10^k is correctly rounded.
fn fast_decimal(b: &[u8]) -> Option<f64> {
    let (neg, rest) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    let mut m: u64 = 0;
    let mut digits = 0;
    let mut frac = 0;
    let mut seen_dot = false;
    let mut any = false;
    for &c in rest {
        match c {
            b'0'..=b'9' => {
                any = true;
                if m == 0 && c == b'0' {
                    if seen_dot {
                        frac += 1;
                    }
                    continue;
                }
                m = m * 10 + (c - b'0') as u64;
                digits += 1;
                if seen_dot {
                    frac += 1;
                }
            }
            b'.' if !seen_dot => seen_dot = true,
            _ => return None,
        }
    }
    if !any || digits > 15 || frac > 22 {
        return None;
    }
    let v = m as f64 / crate::js::pow10(frac);
    Some(if neg { -v } else { v })
}

pub fn parse_path_data(string: &str) -> Vec<PathItem> {
    let s = string.as_bytes();
    let mut path = Vec::new();
    let mut command: Option<char> = None;
    let mut args = Args::new();
    // index of a pushed `z` that still shares svgo's `args` array
    let mut z_alias: Option<usize> = None;
    let mut count = 0;
    let mut can_have_comma = false;
    let mut had_comma = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if is_ws(c) {
            i += 1;
            continue;
        }
        if can_have_comma && c == b',' {
            if had_comma {
                break;
            }
            had_comma = true;
            i += 1;
            continue;
        }
        if let Some(n) = args_count(c as char) {
            if had_comma {
                return path;
            }
            if command.is_none() {
                if c != b'M' && c != b'm' {
                    return path;
                }
            } else if !args.is_empty() {
                return path;
            }
            command = Some(c as char);
            args = Args::new();
            z_alias = None;
            count = n;
            can_have_comma = false;
            if count == 0 {
                path.push(PathItem {
                    command: c as char,
                    args: Args::new(),
                });
                z_alias = Some(path.len() - 1);
            }
            i += 1;
            continue;
        }
        let Some(cmd) = command else { return path };
        let mut new_cursor = i;
        let mut number = None;
        if cmd == 'A' || cmd == 'a' {
            let pos = args.len();
            if matches!(pos, 0 | 1 | 2 | 5 | 6) {
                (new_cursor, number) = read_number(s, i);
            }
            if pos == 3 || pos == 4 {
                if c == b'0' {
                    number = Some(0.0);
                }
                if c == b'1' {
                    number = Some(1.0);
                }
            }
        } else {
            (new_cursor, number) = read_number(s, i);
        }
        let Some(number) = number else { return path };
        args.push(number);
        if let Some(z) = z_alias {
            path[z].args.push(number);
        }
        can_have_comma = true;
        had_comma = false;
        i = new_cursor;
        if args.len() == count {
            if cmd == 'A' || cmd == 'a' {
                args[0] = args[0].abs();
                args[1] = args[1].abs();
            }
            path.push(PathItem {
                command: cmd,
                args: std::mem::take(&mut args),
            });
            if cmd == 'M' {
                command = Some('L');
            }
            if cmd == 'm' {
                command = Some('l');
            }
        }
        i += 1;
    }
    path
}

fn stringify_args(
    out: &mut String,
    command: char,
    args: &[f64],
    precision: Option<i32>,
    disable_space_after_flags: bool,
) {
    let mut previous = f64::NAN;
    let pow = precision.map(js::pow10);
    for (i, &a) in args.iter().enumerate() {
        let rounded = match pow {
            Some(pow) => js::round(a * pow) / pow,
            None => a,
        };
        // removeLeadingZero output starts with a non-digit for "." / "-" / NaN / Infinity
        let first_non_digit = rounded < 0.0
            || (1e-6..1.0).contains(&rounded)
            || rounded.is_nan()
            || rounded == f64::INFINITY;
        let no_space = (disable_space_after_flags
            && (command == 'A' || command == 'a')
            && (i % 7 == 4 || i % 7 == 5))
            || i == 0
            || rounded < 0.0
            || (!js::is_integer(previous) && first_non_digit);
        if !no_space {
            out.push(' ');
        }
        push_num(out, rounded);
        previous = rounded;
    }
}

pub fn stringify_path_data(
    path: &[PathItem],
    precision: Option<i32>,
    disable_space_after_flags: bool,
) -> String {
    let mut out = String::with_capacity(path.len() * 16);
    if path.is_empty() {
        return out;
    }
    if path.len() == 1 {
        out.push(path[0].command);
        stringify_args(
            &mut out,
            path[0].command,
            &path[0].args,
            precision,
            disable_space_after_flags,
        );
        return out;
    }
    let mut prev_cmd = path[0].command;
    let mut prev_args: Vec<f64> = path[0].args.to_vec();
    if path[1].command == 'L' {
        prev_cmd = 'M';
    } else if path[1].command == 'l' {
        prev_cmd = 'm';
    }
    for i in 1..path.len() {
        let PathItem { command, args } = &path[i];
        let command = *command;
        if (prev_cmd == command && prev_cmd != 'M' && prev_cmd != 'm')
            || (prev_cmd == 'M' && command == 'L')
            || (prev_cmd == 'm' && command == 'l')
        {
            prev_args.extend_from_slice(args);
            if i == path.len() - 1 {
                out.push(prev_cmd);
                stringify_args(
                    &mut out,
                    prev_cmd,
                    &prev_args,
                    precision,
                    disable_space_after_flags,
                );
            }
        } else {
            out.push(prev_cmd);
            stringify_args(
                &mut out,
                prev_cmd,
                &prev_args,
                precision,
                disable_space_after_flags,
            );
            if i == path.len() - 1 {
                out.push(command);
                stringify_args(
                    &mut out,
                    command,
                    args,
                    precision,
                    disable_space_after_flags,
                );
            } else {
                prev_cmd = command;
                prev_args = args.to_vec();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_shares_args_with_following_numbers() {
        let p = parse_path_data("M240 1h239v358z240");
        assert_eq!(p.len(), 4);
        assert_eq!(&p[3].args[..], &[240.0]);
        assert_eq!(stringify_path_data(&p, None, false), "M240 1h239v358z240");
        let p = parse_path_data("M0 0z1 2 3 4 5 6 7 8 9 10l1 1");
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].args.len(), 10);
    }
}
