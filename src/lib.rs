//! svgtrim: a Rust port of svgo (https://github.com/svg/svgo) producing the
//! same output as svgo 4.1.0.

pub mod collections;
pub mod js;
pub mod parser;
pub mod stringifier;
pub mod xast;

pub use stringifier::Js2Svg;

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub js2svg: Js2Svg,
}

#[derive(Debug)]
pub enum Error {
    Parse(parser::ParseError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Parse(e) => write!(f, "SvgoParserError: {}", e),
        }
    }
}

impl std::error::Error for Error {}

/// Optimize an SVG string, as svgo's `optimize(input, config)`. With no
/// plugins yet this is a parse + stringify round trip.
pub fn optimize(input: &str, config: &Config) -> Result<String, Error> {
    let doc = parser::parse_svg(input).map_err(Error::Parse)?;
    Ok(stringifier::stringify(&doc, &config.js2svg))
}
