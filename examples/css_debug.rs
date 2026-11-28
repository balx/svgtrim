//! Prints css-tree style re-generation of a stylesheet (debug helper).
//! Usage: cargo run --example css_debug -- <file.css> [legacy]
use svgtrim::css::generator::{Flavor, generate};
use svgtrim::css::parser::{Context, Options, parse};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let css = std::fs::read_to_string(&args[0]).unwrap();
    let legacy = args.get(1).is_some();
    let o = if legacy {
        Options {
            legacy: true,
            ..Default::default()
        }
    } else {
        Options {
            parse_value: false,
            parse_custom_property: false,
            ..Default::default()
        }
    };
    match parse(&css, Context::StyleSheet, o) {
        Some(n) => println!(
            "{}",
            generate(
                &n,
                if legacy {
                    Flavor::Csso
                } else {
                    Flavor::CssTree
                }
            )
        ),
        None => println!("PARSE ERROR"),
    }
    if legacy {
        println!(
            "{:?}",
            svgtrim::css::csso::minify(&css, None, Default::default())
        );
    }
}
