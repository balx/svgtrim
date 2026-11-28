//! svgtrim: a Rust port of svgo (https://github.com/svg/svgo) producing the
//! same output as svgo 4.1.0.

pub mod collections;
pub mod css;
pub mod js;
pub mod json;
pub mod parser;
pub mod path;
pub mod plugins;
pub mod stringifier;
pub mod style;
pub mod tools;
pub mod xast;

pub use json::Json;
pub use stringifier::Js2Svg;

#[derive(Clone, Debug)]
pub struct PluginConfig {
    pub name: String,
    pub params: Json,
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub js2svg: Js2Svg,
    /// None means `['preset-default']`.
    pub plugins: Option<Vec<PluginConfig>>,
}

#[derive(Debug)]
pub enum Error {
    Parse(parser::ParseError),
    Plugin(String, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Parse(e) => write!(f, "SvgoParserError: {}", e),
            Error::Plugin(p, e) => write!(f, "Error in plugin {}: {}", p, e),
        }
    }
}

impl std::error::Error for Error {}

thread_local! {
    static CRASH: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Records an error where svgo itself would throw mid-plugin (e.g. css-select
/// rejecting a selector), so the optimization fails the same way.
pub(crate) fn crash(msg: impl Into<String>) {
    CRASH.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(msg.into());
        }
    });
}

pub(crate) fn take_crash() -> Option<String> {
    CRASH.with(|c| c.borrow_mut().take())
}

/// Optimize an SVG string, as svgo's `optimize(input, config)` (single pass).
pub fn optimize(input: &str, config: &Config) -> Result<String, Error> {
    style::clear_caches();
    take_crash();
    let mut doc = parser::parse_svg(input).map_err(Error::Parse)?;
    let default = vec![PluginConfig {
        name: "preset-default".into(),
        params: Json::Obj(vec![]),
    }];
    let list = config.plugins.as_ref().unwrap_or(&default);
    for p in list {
        let params = match &p.params {
            Json::Obj(_) => p.params.clone(),
            _ => Json::Obj(vec![]),
        };
        plugins::invoke(&p.name, &mut doc, &params, 0);
        if let Some(e) = doc.error.take() {
            return Err(Error::Plugin(p.name.clone(), e));
        }
    }
    Ok(stringifier::stringify(&doc, &config.js2svg))
}
