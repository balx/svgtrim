//! Differential test against svgo reference outputs.
//!
//! Usage: cargo run --release --example corpus_diff -- <input-dir> <svgo-output-dir> [<our-output-dir>]
//! Set CONFIG=<config.json> to use the same svgo config as `scripts/svgo-ref.mjs`.
//!
//! The svgo outputs come from `node scripts/svgo-ref.mjs` (same relative
//! paths; `<file>.error` where svgo rejected the input). Prints the number of
//! byte-identical outputs and lists mismatches.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use svgtrim::{Config, optimize};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
            out.push(p);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (input, refdir) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let ours = args.get(2).map(PathBuf::from);
    let mut files = Vec::new();
    walk(&input, &mut files);
    let config = match std::env::var("CONFIG").ok().filter(|p| !p.is_empty()) {
        Some(p) => {
            Config::from_json(&svgtrim::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap())
                .unwrap()
        }
        None => Config::default(),
    };
    let next = AtomicUsize::new(0);
    let identical = AtomicUsize::new(0);
    let both_error = AtomicUsize::new(0);
    let mismatches = Mutex::new(Vec::<String>::new());
    let timings = Mutex::new(Vec::<(u128, String)>::new());
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(f) = files.get(i) else { break };
                    let rel = f.strip_prefix(&input).unwrap();
                    let rpath = refdir.join(rel);
                    let mut epath = rpath.clone().into_os_string();
                    epath.push(".error");
                    let data = String::from_utf8_lossy(&std::fs::read(f).unwrap()).into_owned();
                    let t0 = std::time::Instant::now();
                    let result = std::panic::catch_unwind(|| optimize(&data, &config));
                    timings
                        .lock()
                        .unwrap()
                        .push((t0.elapsed().as_micros(), rel.display().to_string()));
                    let svgo_err = Path::new(&epath).exists();
                    let line = match (result, svgo_err) {
                        (Ok(Err(_)), true) => {
                            both_error.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        (Ok(Ok(out)), false) => {
                            let expected = std::fs::read(&rpath).unwrap_or_default();
                            if out.as_bytes() == expected.as_slice() {
                                identical.fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                            if let Some(o) = &ours {
                                let p = o.join(rel);
                                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                                std::fs::write(p, &out).unwrap();
                            }
                            format!("DIFF  {}", rel.display())
                        }
                        (Ok(Ok(_)), true) => format!("OK-BUT-SVGO-ERRORS {}", rel.display()),
                        (Ok(Err(e)), false) => format!("ERROR {} ({})", rel.display(), e),
                        (Err(_), _) => format!("PANIC {}", rel.display()),
                    };
                    mismatches.lock().unwrap().push(line);
                }
            });
        }
    });
    let mut m = mismatches.into_inner().unwrap();
    m.sort();
    for l in &m {
        println!("{}", l);
    }
    let mut t = timings.into_inner().unwrap();
    t.sort();
    let sum: u128 = t.iter().map(|x| x.0).sum();
    if std::env::var("TIMINGS").is_ok() {
        for (us, f) in t.iter().rev().take(10) {
            println!("SLOW {:>8.1} ms {}", *us as f64 / 1000.0, f);
        }
        println!("total optimize time {:.1} s", sum as f64 / 1e6);
    }
    let total = files.len();
    let both_err = both_error.load(Ordering::Relaxed);
    let ident = identical.load(Ordering::Relaxed);
    let compared = total - both_err;
    println!(
        "\n{}: {} files, {} rejected by both, {} / {} identical ({:.2}%)",
        input.display(),
        total,
        both_err,
        ident,
        compared,
        if compared > 0 {
            ident as f64 * 100.0 / compared as f64
        } else {
            100.0
        }
    );
}
