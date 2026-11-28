//! svgtrim CLI, mirroring svgo's command line.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use svgtrim::{Config, Json, optimize};

const SVGO_VERSION: &str = "4.1.0";

const HELP: &str = "Usage: svgtrim [options] [INPUT...]

A fast SVG optimizer, output-compatible with svgo 4.1.0

Arguments:
  INPUT                      Alias to --input

Options:
  -v, --version              output the version number
  -i, --input <INPUT...>     Input files, \"-\" for STDIN
  -s, --string <STRING>      Input SVG data string
  -f, --folder <FOLDER>      Input folder, optimize and rewrite all *.svg files
  -o, --output <OUTPUT...>   Output file or folder (by default the same as the input), \"-\" for STDOUT
  -p, --precision <INTEGER>  Set number of digits in the fractional part, overrides plugins params
  --config <CONFIG>          Custom config file (JSON, same shape as svgo.config.js's export)
  --datauri <FORMAT>         Output as Data URI string (base64), URI encoded (enc) or unencoded (unenc)
  --multipass                Pass over SVGs multiple times to ensure all optimizations are applied
  --pretty                   Make SVG pretty printed
  --indent <INTEGER>         Indent number when pretty printing SVGs
  --eol <EOL>                Line break to use when outputting SVG: lf, crlf. If unspecified, uses platform default.
  --final-newline            Ensure SVG ends with a line break
  -r, --recursive            Use with '--folder'. Optimizes *.svg files in folders recursively.
  --exclude <PATTERN...>     Use with '--folder'. Exclude files whose name contains PATTERN.
  -j, --jobs <N>             Use with '--folder'. Worker threads (default: number of CPUs).
  -q, --quiet                Only output error messages, not regular status messages
  --show-plugins             Show available plugins and exit
  --no-color                 Output plain text without color
  -h, --help                 display help for command
";

fn die(msg: &str) -> ! {
    eprintln!("{}", msg);
    exit(1)
}

#[derive(Default)]
struct Opts {
    input: Vec<String>,
    string: Option<String>,
    folder: Option<String>,
    output: Vec<String>,
    precision: Option<String>,
    config: Option<String>,
    datauri: Option<String>,
    multipass: bool,
    pretty: bool,
    indent: Option<String>,
    eol: Option<String>,
    final_newline: bool,
    recursive: bool,
    exclude: Vec<String>,
    jobs: Option<usize>,
    quiet: bool,
    show_plugins: bool,
}

fn parse_args() -> Opts {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Opts::default();
    let mut i = 0;
    let takes_many = |s: &str| matches!(s, "-i" | "--input" | "-o" | "--output" | "--exclude");
    while i < args.len() {
        let a = args[i].clone();
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let value = |i: &mut usize| -> String {
            if let Some(v) = &inline {
                return v.clone();
            }
            *i += 1;
            match args.get(*i) {
                Some(v) => v.clone(),
                None => die(&format!("error: option '{}' argument missing", flag)),
            }
        };
        match flag.as_str() {
            "-v" | "--version" => {
                println!(
                    "{} (svgo {} compatible)",
                    env!("CARGO_PKG_VERSION"),
                    SVGO_VERSION
                );
                exit(0);
            }
            "-h" | "--help" => {
                print!("{}", HELP);
                exit(0);
            }
            "-s" | "--string" => o.string = Some(value(&mut i)),
            "-f" | "--folder" => o.folder = Some(value(&mut i)),
            "-p" | "--precision" => o.precision = Some(value(&mut i)),
            "--config" => o.config = Some(value(&mut i)),
            "--datauri" => o.datauri = Some(value(&mut i)),
            "--multipass" => o.multipass = true,
            "--pretty" => o.pretty = true,
            "--indent" => o.indent = Some(value(&mut i)),
            "--eol" => o.eol = Some(value(&mut i)),
            "--final-newline" => o.final_newline = true,
            "-r" | "--recursive" => o.recursive = true,
            "-j" | "--jobs" => {
                o.jobs = Some(value(&mut i).parse().unwrap_or_else(|_| {
                    die("error: option '-j, --jobs' argument must be an integer number")
                }))
            }
            "-q" | "--quiet" => o.quiet = true,
            "--show-plugins" => o.show_plugins = true,
            "--no-color" | "--color" => {}
            f if takes_many(f) => {
                let mut vals = vec![value(&mut i)];
                if inline.is_none() {
                    while i + 1 < args.len()
                        && (!args[i + 1].starts_with('-') || args[i + 1] == "-")
                    {
                        i += 1;
                        vals.push(args[i].clone());
                    }
                }
                match f {
                    "-i" | "--input" => o.input.extend(vals),
                    "-o" | "--output" => o.output.extend(vals),
                    _ => o.exclude.extend(vals),
                }
            }
            f if f.starts_with('-') && f != "-" => die(&format!("error: unknown option '{}'", f)),
            _ => o.input.push(a),
        }
        i += 1;
    }
    o
}

struct Job {
    input: Option<PathBuf>,
    output: String,
    data: Option<String>,
}

fn main() {
    let o = parse_args();
    if let Some(d) = &o.datauri
        && !matches!(d.as_str(), "base64" | "enc" | "unenc")
    {
        die(
            "error: option '--datauri' must have one of the following values: 'base64', 'enc' or 'unenc'",
        );
    }
    let indent: Option<i64> = o.indent.as_ref().map(|s| {
        parse_int(s)
            .unwrap_or_else(|| die("error: option '--indent' argument must be an integer number"))
    });
    if let Some(e) = &o.eol
        && e != "lf"
        && e != "crlf"
    {
        die("error: option '--eol' must have one of the following values: 'lf' or 'crlf'");
    }
    if o.show_plugins {
        println!("Currently available plugins:");
        for p in svgtrim::plugins::PRESET_DEFAULT {
            println!(" [ {} ] (preset-default)", p);
        }
        return;
    }
    if (o.input.is_empty() || o.input[0] == "-")
        && o.string.is_none()
        && o.folder.is_none()
        && std::io::stdin().is_terminal()
    {
        print!("{}", HELP);
        return;
    }

    let mut config = match &o.config {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|e| die(&format!("Error: cannot read config \"{}\": {}", path, e)));
            let json = svgtrim::json::parse(&text)
                .unwrap_or_else(|e| die(&format!("Error: invalid config \"{}\": {}", path, e)));
            Config::from_json(&json).unwrap_or_else(|e| die(&format!("Error: {}", e)))
        }
        None => Config::default(),
    };
    if let Some(p) = &o.precision {
        let n = parse_int(p).unwrap_or_else(|| {
            die("error: option '-p, --precision' argument must be an integer number")
        });
        config.float_precision = Some(n.clamp(0, 20) as f64);
    }
    if o.multipass {
        config.multipass = true;
    }
    if o.pretty {
        config.js2svg.pretty = true;
        if let Some(n) = indent {
            config.js2svg.indent = if n < 0 {
                "\t".into()
            } else {
                " ".repeat(n as usize)
            };
        }
    }
    if let Some(e) = &o.eol {
        config.js2svg.eol = if e == "crlf" { "\r\n" } else { "\n" };
    }
    if o.final_newline {
        config.js2svg.final_newline = true;
    }
    if let Some(d) = &o.datauri {
        config.datauri = Some(d.clone());
    }
    let _ = Json::Null;

    let mut output = o.output.clone();
    let input = o.input.clone();
    if !output.is_empty() {
        if !input.is_empty() && input[0] != "-" {
            if output.len() == 1 && is_dir(&output[0]) {
                let dir = output[0].clone();
                output = input
                    .iter()
                    .map(|f| {
                        if is_dir(f) {
                            f.clone()
                        } else {
                            Path::new(&dir)
                                .join(Path::new(f).file_name().unwrap_or_default())
                                .to_string_lossy()
                                .into_owned()
                        }
                    })
                    .collect();
            } else if output.len() < input.len() {
                output.extend(input[output.len()..].iter().cloned());
            }
        }
    } else if !input.is_empty() {
        output = input.clone();
    } else if o.string.is_some() {
        output = vec!["-".into()];
    }

    let mut jobs: Vec<Job> = Vec::new();
    if let Some(folder) = &o.folder {
        let out_dir = output.first().cloned().unwrap_or_else(|| folder.clone());
        if !o.quiet {
            println!("Processing directory '{}':\n", folder);
        }
        let before = jobs.len();
        collect_folder(Path::new(folder), Path::new(&out_dir), &o, &mut jobs);
        if jobs.len() == before {
            die(&format!(
                "Error: No SVG files have been found in '{}' directory.",
                folder
            ));
        }
    }
    if !input.is_empty() {
        if input[0] == "-" {
            let mut data = String::new();
            std::io::stdin()
                .read_to_string(&mut data)
                .unwrap_or_else(|e| die(&e.to_string()));
            jobs.push(Job {
                input: None,
                output: output.first().cloned().unwrap_or("-".into()),
                data: Some(data),
            });
        } else {
            for (n, f) in input.iter().enumerate() {
                let p = PathBuf::from(f);
                if p.is_dir() {
                    collect_folder(&p, Path::new(&output[n]), &o, &mut jobs);
                } else {
                    jobs.push(Job {
                        input: Some(p),
                        output: output[n].clone(),
                        data: None,
                    });
                }
            }
        }
    } else if let Some(s) = &o.string {
        jobs.push(Job {
            input: None,
            output: output[0].clone(),
            data: Some(decode_datauri(s)),
        });
    }

    // create output directories once instead of per file
    let mut dirs: Vec<&Path> = jobs
        .iter()
        .filter(|j| j.output != "-")
        .filter_map(|j| Path::new(&j.output).parent())
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    dirs.sort();
    dirs.dedup();
    for d in dirs {
        let _ = std::fs::create_dir_all(d);
    }
    run(jobs, &config, o.quiet, o.jobs);
}

fn parse_int(s: &str) -> Option<i64> {
    // Number.parseInt: leading integer prefix
    let t = s.trim_start();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let v: i64 = digits[..end].parse().ok()?;
    Some(if neg { -v } else { v })
}

fn is_dir(p: &str) -> bool {
    match std::fs::symlink_metadata(p) {
        Ok(m) => m.is_dir(),
        Err(_) => p.ends_with(std::path::MAIN_SEPARATOR),
    }
}

fn collect_folder(dir: &Path, out: &Path, o: &Opts, jobs: &mut Vec<Job>) {
    let mut entries: Vec<(String, bool)> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| {
                let is_dir = e
                    .file_type()
                    .is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()));
                (e.file_name().to_string_lossy().into_owned(), is_dir)
            })
            .collect(),
        Err(_) => die(&format!(
            "Error: no such file or directory '{}'.",
            dir.display()
        )),
    };
    entries.sort();
    let is_svg =
        |n: &str| n.len() >= 4 && n.as_bytes()[n.len() - 4..].eq_ignore_ascii_case(b".svg");
    for (name, is_dir) in &entries {
        if !is_dir && is_svg(name) && !o.exclude.iter().any(|p| name.contains(p.as_str())) {
            jobs.push(Job {
                input: Some(dir.join(name)),
                output: out.join(name).to_string_lossy().into_owned(),
                data: None,
            });
        }
    }
    if o.recursive {
        for (name, is_dir) in &entries {
            if *is_dir {
                collect_folder(&dir.join(name), &out.join(name), o, jobs);
            }
        }
    }
}

fn decode_datauri(s: &str) -> String {
    let Some(pos) = s.find("data:image/svg+xml") else {
        return s.to_string();
    };
    let rest = &s[pos + 18..];
    let rest = match rest.strip_prefix(";charset=") {
        Some(r) => &r[r.find([';', ',']).unwrap_or(r.len())..],
        None => rest,
    };
    let (b64, rest) = match rest.strip_prefix(";base64") {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let Some(data) = rest.strip_prefix(',') else {
        return s.to_string();
    };
    if b64 {
        return String::from_utf8_lossy(&base64_decode(data)).into_owned();
    }
    if data.starts_with('%') {
        return percent_decode(data);
    }
    if data.starts_with('<') {
        return data.to_string();
    }
    s.to_string()
}

fn base64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for v in s.bytes().filter_map(val) {
        buf = buf << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 3 <= b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn run(jobs: Vec<Job>, config: &Config, quiet: bool, threads: Option<usize>) {
    let n = threads
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
        .max(1)
        .min(jobs.len().max(1));
    let next = AtomicUsize::new(0);
    let stdout = Mutex::new(());
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(job) = jobs.get(i) else { break };
        process(job, config, quiet, &stdout);
    };
    if n == 1 {
        work();
    } else {
        std::thread::scope(|s| {
            for _ in 0..n {
                s.spawn(work);
            }
        });
    }
}

fn process(job: &Job, config: &Config, quiet: bool, lock: &Mutex<()>) {
    let data = match &job.data {
        Some(d) => d.clone(),
        None => {
            let path = job.input.as_ref().unwrap();
            match std::fs::read(path) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => die(&format!(
                    "Error: no such file or directory '{}'.",
                    path.display()
                )),
                Err(e) => die(&format!("Error: {}", e)),
            }
        }
    };
    let start = Instant::now();
    let outcome = std::panic::catch_unwind(|| optimize(&data, config)).unwrap_or_else(|_| {
        let name = job
            .input
            .as_ref()
            .map_or("<stdin>".into(), |p| p.display().to_string());
        die(&format!(
            "Error: internal error while optimizing {} (this is a svgtrim bug, please report it)",
            name
        ))
    });
    let result = match outcome {
        Ok(r) => r,
        Err(e) => {
            let _g = lock.lock();
            let file = job.input.as_ref().map(|p| p.to_string_lossy().into_owned());
            match &e {
                svgtrim::Error::Parse(pe) => eprintln!("{}", pe.render(&data, file.as_deref())),
                other => eprintln!("{}", other),
            }
            exit(1);
        }
    };
    let ms = start.elapsed().as_millis();
    if job.output == "-" {
        let _g = lock.lock();
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(result.as_bytes());
        let _ = out.flush();
        return;
    }
    let out = Path::new(&job.output);
    // like svgo: writing onto a directory (EISDIR) writes <dir>/<input name>
    if let Err(e) = std::fs::write(out, &result) {
        let name = job.input.as_ref().and_then(|p| p.file_name());
        match name {
            Some(name) if out.is_dir() => {
                if let Err(e) = std::fs::write(out.join(name), &result) {
                    die(&format!("Error: {}", e));
                }
            }
            _ => die(&format!("Error: {}", e)),
        }
    }
    if !quiet {
        let _g = lock.lock();
        if let Some(p) = &job.input {
            println!("\n{}:", p.file_name().unwrap_or_default().to_string_lossy());
        }
        println!("Done in {} ms!", ms);
        let (a, b) = (data.len() as f64, result.len() as f64);
        let profit = 100.0 - b * 100.0 / a;
        let kib =
            |x: f64| svgtrim::js::num_to_string(svgtrim::js::round(x / 1024.0 * 1000.0) / 1000.0);
        println!(
            "{} KiB {} {}% = {} KiB",
            kib(a),
            if profit < 0.0 { "+" } else { "-" },
            svgtrim::js::num_to_string((svgtrim::js::round(profit * 10.0) / 10.0).abs()),
            kib(b)
        );
    }
}
