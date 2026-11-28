//! Runs svgo's own plugin fixtures (test/plugins/*.svg.txt from svgo 4.1.0,
//! MIT, vendored in tests/fixtures/plugins) the same way svgo's test runner
//! does: pretty output, each plugin applied twice to check idempotence.
//!
//! `cargo test --test fixtures -- --nocapture` prints the per-plugin table.

use std::collections::BTreeMap;
use svgtrim::{Config, PluginConfig, json, optimize};

fn normalize(s: &str) -> String {
    s.trim().replace("\r\n", "\n")
}

fn split_trim<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let parts: Vec<&str> = s.split(sep).collect();
    let n = parts.len();
    parts
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let p = if i > 0 { p.trim_start() } else { p };
            if i + 1 < n { p.trim_end() } else { p }
        })
        .collect()
}

fn run_fixture(name: &str, text: &str) -> Result<(), String> {
    let data = normalize(text);
    let items = split_trim(&data, "===");
    let test = if items.len() == 2 { items[1] } else { items[0] };
    let parts = split_trim(test, "@@@");
    let (original, should) = (parts[0], parts.get(1).copied().unwrap_or(""));
    let params = match parts.get(2) {
        Some(p) => json::parse(p).map_err(|e| format!("params: {}", e))?,
        None => json::Json::Obj(vec![]),
    };
    let mut config = Config::default();
    config.js2svg.pretty = true;
    config.plugins = Some(vec![PluginConfig {
        name: name.to_string(),
        params,
    }]);
    let passes = if name == "addAttributesToSVGElement" || name == "convertTransform" {
        1
    } else {
        2
    };
    let mut last = original.to_string();
    for _ in 0..passes {
        let out = std::panic::catch_unwind(|| optimize(&last, &config))
            .map_err(|_| "panic".to_string())?;
        let out = out.map_err(|e| e.to_string())?;
        if normalize(&out) != should {
            return Err(format!(
                "--- expected\n{}\n--- actual\n{}",
                should,
                normalize(&out)
            ));
        }
        last = out;
    }
    Ok(())
}

#[test]
fn svgo_plugin_fixtures() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plugins");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let filter = std::env::var("FIXTURE").ok();
    let mut table: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for f in files {
        let file = f.file_name().unwrap().to_string_lossy().into_owned();
        let Some(stem) = file.strip_suffix(".svg.txt") else {
            continue;
        };
        let Some((name, _)) = stem.rsplit_once('.') else {
            continue;
        };
        if filter
            .as_ref()
            .is_some_and(|flt| !stem.starts_with(flt.as_str()))
        {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        let e = table.entry(name.to_string()).or_default();
        e.1 += 1;
        match run_fixture(name, &text) {
            Ok(()) => e.0 += 1,
            Err(msg) => failures.push((stem.to_string(), msg)),
        }
    }
    let verbose = std::env::var("VERBOSE").is_ok();
    for (stem, msg) in &failures {
        println!("FAIL {}", stem);
        if verbose {
            println!("{}\n", msg);
        }
    }
    let (mut pass, mut total) = (0, 0);
    println!("\n| plugin | passed | total |\n|---|---|---|");
    for (name, (p, t)) in &table {
        println!("| {} | {} | {} |", name, p, t);
        pass += p;
        total += t;
    }
    println!("| **all** | {} | {} |", pass, total);
    let allowed: Vec<String> = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/known-failures.txt"
    ))
    .unwrap_or_default()
    .lines()
    .map(|l| l.split('#').next().unwrap().trim().to_string())
    .filter(|l| !l.is_empty())
    .collect();
    let unexpected: Vec<_> = failures
        .iter()
        .filter(|(s, _)| !allowed.contains(s))
        .map(|(s, _)| s.clone())
        .collect();
    assert!(
        unexpected.is_empty(),
        "unexpected fixture failures: {:?}",
        unexpected
    );
}
