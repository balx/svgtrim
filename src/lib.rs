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
    pub multipass: bool,
    pub float_precision: Option<f64>,
    pub js2svg: Js2Svg,
    /// None means `['preset-default']`.
    pub plugins: Option<Vec<PluginConfig>>,
    pub datauri: Option<String>,
}

#[derive(Debug)]
pub enum Error {
    Parse(parser::ParseError),
    Config(String),
    Plugin(String, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Parse(e) => write!(f, "SvgoParserError: {}", e),
            Error::Config(e) => write!(f, "Error: {}", e),
            Error::Plugin(p, e) => write!(f, "Error in plugin {}: {}", p, e),
        }
    }
}

impl std::error::Error for Error {}

impl Config {
    /// Build a config from an svgo-style JSON object.
    pub fn from_json(v: &Json) -> Result<Config, String> {
        let mut c = Config::default();
        if !matches!(v, Json::Obj(_)) {
            return Err("Config should be an object".into());
        }
        if let Some(m) = v.get("multipass") {
            c.multipass = m.truthy();
        }
        if let Some(p) = v.get("floatPrecision").and_then(Json::as_f64) {
            c.float_precision = Some(p);
        }
        if let Some(d) = v.get("datauri").and_then(Json::as_str) {
            c.datauri = Some(d.to_string());
        }
        if let Some(j) = v.get("js2svg") {
            if let Some(p) = j.get("pretty") {
                c.js2svg.pretty = p.truthy();
            }
            match j.get("indent") {
                Some(Json::Num(n)) => {
                    c.js2svg.indent = if *n < 0.0 {
                        "\t".into()
                    } else {
                        " ".repeat(*n as usize)
                    }
                }
                Some(Json::Str(s)) => c.js2svg.indent = s.clone(),
                _ => {}
            }
            if let Some(e) = j.get("eol").and_then(Json::as_str) {
                c.js2svg.eol = if e == "crlf" { "\r\n" } else { "\n" };
            }
            if let Some(f) = j.get("finalNewline") {
                c.js2svg.final_newline = f.truthy();
            }
            if let Some(f) = j.get("useShortTags") {
                c.js2svg.use_short_tags = f.truthy();
            }
        }
        if let Some(list) = v.get("plugins") {
            let list = list
                .as_arr()
                .ok_or("malformed config, `plugins` property must be an array.")?;
            let mut out = Vec::new();
            for p in list {
                let (name, params) = match p {
                    Json::Null => continue,
                    Json::Str(s) => (s.clone(), Json::Obj(vec![])),
                    Json::Obj(_) => {
                        let name = p
                            .get("name")
                            .and_then(Json::as_str)
                            .ok_or("Plugin name must be specified")?;
                        if p.get("fn").is_some() {
                            return Err(format!("custom plugin \"{}\" is not supported", name));
                        }
                        (
                            name.to_string(),
                            p.get("params").cloned().unwrap_or(Json::Obj(vec![])),
                        )
                    }
                    _ => continue,
                };
                let name = if name == "removeScriptElement" {
                    "removeScripts".to_string()
                } else {
                    name
                };
                if name != "preset-default" && plugins::get(&name).is_none() {
                    return Err(format!("Unknown builtin plugin \"{}\" specified.", name));
                }
                out.push(PluginConfig { name, params });
            }
            c.plugins = Some(out);
        }
        Ok(c)
    }
}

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

/// Optimize an SVG string, as svgo's `optimize(input, config)`.
pub fn optimize(input: &str, config: &Config) -> Result<String, Error> {
    let max_pass = if config.multipass { 10 } else { 1 };
    style::clear_caches();
    take_crash();
    let mut prev_size = usize::MAX;
    let mut input = input.to_string();
    let mut output = String::new();
    let default = vec![PluginConfig {
        name: "preset-default".into(),
        params: Json::Obj(vec![]),
    }];
    let list = config.plugins.as_ref().unwrap_or(&default);
    for pass in 0..max_pass {
        let mut doc = parser::parse_svg(&input).map_err(Error::Parse)?;
        let mut global = Json::Obj(vec![]);
        if let Some(p) = config.float_precision {
            global.merge(&Json::Obj(vec![("floatPrecision".into(), Json::Num(p))]));
        }
        for p in list {
            let mut params = match &p.params {
                Json::Obj(_) => p.params.clone(),
                _ => Json::Obj(vec![]),
            };
            params.merge(&global);
            plugins::invoke(&p.name, &mut doc, &params, pass);
            if let Some(e) = doc.error.take() {
                return Err(Error::Plugin(p.name.clone(), e));
            }
        }
        output = stringifier::stringify(&doc, &config.js2svg);
        let size = js::utf16_len(&output);
        if size < prev_size {
            input = output.clone();
            prev_size = size;
        } else {
            break;
        }
    }
    if let Some(kind) = &config.datauri {
        output = tools::encode_svg_datauri(&output, kind);
    }
    Ok(output)
}
