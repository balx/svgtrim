//! Optimize one file N times in-process (for profiling).
//! Usage: cargo run --release --example repeat -- <file.svg> <n>
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = std::path::Path::new(&args[0]);
    let inputs: Vec<String> = if path.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        v.sort();
        v.iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect()
    } else {
        vec![std::fs::read_to_string(path).unwrap()]
    };
    let data = &inputs[0];
    let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    if std::env::var_os("PHASES").is_some() {
        phases(data);
    }
    let mut config = svgtrim::Config::default();
    if let Ok(only) = std::env::var("ONLY") {
        config.plugins = Some(
            only.split(',')
                .map(|n| svgtrim::PluginConfig {
                    name: n.into(),
                    params: svgtrim::Json::Obj(vec![]),
                })
                .collect(),
        );
    }
    let t = std::time::Instant::now();
    for _ in 0..n {
        for d in &inputs {
            std::hint::black_box(svgtrim::optimize(d, &config).unwrap());
        }
    }
    eprintln!(
        "{:.2} ms/iter",
        t.elapsed().as_secs_f64() * 1000.0 / n as f64
    );
}

#[allow(dead_code)]
fn phases(data: &str) {
    let t = std::time::Instant::now();
    let doc = svgtrim::parser::parse_svg(data).unwrap();
    eprintln!("parse {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = std::time::Instant::now();
    let s = svgtrim::stringifier::stringify(&doc, &Default::default());
    eprintln!(
        "stringify {:.2} ms ({} bytes)",
        t.elapsed().as_secs_f64() * 1000.0,
        s.len()
    );
}
