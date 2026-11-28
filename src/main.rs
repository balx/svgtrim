//! svgtrim CLI, mirroring svgo's command line.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::process::exit;
use svgtrim::{Config, optimize};

const SVGO_VERSION: &str = "4.1.0";

const HELP: &str = "Usage: svgtrim [options] [INPUT...]

A fast SVG optimizer, output-compatible with svgo 4.1.0

Arguments:
  INPUT                      Alias to --input

Options:
  -v, --version              output the version number
  -i, --input <INPUT...>     Input files, \"-\" for STDIN
  -o, --output <OUTPUT...>   Output file (by default the same as the input), \"-\" for STDOUT
  --pretty                   Make SVG pretty printed
  -h, --help                 display help for command
";

fn die(msg: &str) -> ! {
    eprintln!("{}", msg);
    exit(1)
}

#[derive(Default)]
struct Opts {
    input: Vec<String>,
    output: Vec<String>,
    pretty: bool,
}

fn parse_args() -> Opts {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Opts::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].clone();
        match a.as_str() {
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
            "--pretty" => o.pretty = true,
            "-i" | "--input" | "-o" | "--output" => {
                let mut vals = Vec::new();
                while i + 1 < args.len() && (!args[i + 1].starts_with('-') || args[i + 1] == "-") {
                    i += 1;
                    vals.push(args[i].clone());
                }
                if vals.is_empty() {
                    die(&format!("error: option '{}' argument missing", a));
                }
                if a == "-i" || a == "--input" {
                    o.input.extend(vals);
                } else {
                    o.output.extend(vals);
                }
            }
            f if f.starts_with('-') && f != "-" => die(&format!("error: unknown option '{}'", f)),
            _ => o.input.push(a),
        }
        i += 1;
    }
    o
}

fn main() {
    let o = parse_args();
    if (o.input.is_empty() || o.input[0] == "-") && std::io::stdin().is_terminal() {
        print!("{}", HELP);
        return;
    }
    let mut config = Config::default();
    if o.pretty {
        config.js2svg.pretty = true;
    }
    if o.input.is_empty() {
        return; // like svgo: without an input there is nothing to do
    }
    if o.input[0] == "-" {
        let mut data = String::new();
        std::io::stdin()
            .read_to_string(&mut data)
            .unwrap_or_else(|e| die(&e.to_string()));
        let output = o.output.first().map_or("-", |s| s.as_str());
        process(None, &data, output, &config);
        return;
    }
    // like svgo: each input is written to the matching output, or in place
    for (n, f) in o.input.iter().enumerate() {
        let path = Path::new(f);
        let data = match std::fs::read(path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => die(&format!(
                "Error: no such file or directory '{}'.",
                path.display()
            )),
            Err(e) => die(&format!("Error: {}", e)),
        };
        let output = o.output.get(n).unwrap_or(f);
        process(Some(path), &data, output, &config);
    }
}

fn process(input: Option<&Path>, data: &str, output: &str, config: &Config) {
    let result = match optimize(data, config) {
        Ok(r) => r,
        Err(e) => {
            let file = input.map(|p| p.to_string_lossy().into_owned());
            match &e {
                svgtrim::Error::Parse(pe) => eprintln!("{}", pe.render(data, file.as_deref())),
                other => eprintln!("{}", other),
            }
            exit(1);
        }
    };
    if output == "-" {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(result.as_bytes());
        let _ = out.flush();
        return;
    }
    if let Err(e) = std::fs::write(output, &result) {
        die(&format!("Error: {}", e));
    }
}
