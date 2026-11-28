//! svgo's builtin plugins (the preset-default set).

use crate::json::Json;
use crate::xast::Doc;

mod basic;
mod cleanup_enable_background;
mod cleanup_ids;
mod cleanup_numeric_values;
mod collapse_groups;
mod convert_colors;
mod convert_shape_to_path;
pub mod convert_transform;
mod inline_styles;
mod merge_paths;
mod minify_styles;
mod move_attrs;
pub mod path_utils;
mod remove_hidden_elems;
mod remove_unknowns_and_defaults;
mod remove_useless_stroke_and_fill;
pub mod transforms;

pub type PluginFn = fn(&mut Doc, &Params);

/// Plugin parameters (a JSON object) with svgo's defaulting semantics.
pub struct Params<'a> {
    pub json: &'a Json,
    pub multipass_count: usize,
}

impl Params<'_> {
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.json.get(key)
    }
    pub fn bool(&self, key: &str, default: bool) -> bool {
        match self.json.get(key) {
            None => default,
            Some(v) => v.truthy(),
        }
    }
    pub fn num(&self, key: &str) -> Option<f64> {
        self.json.get(key).and_then(Json::as_f64)
    }
    pub fn str_list(&self, key: &str) -> Vec<String> {
        match self.json.get(key) {
            Some(Json::Arr(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            Some(Json::Str(s)) => vec![s.clone()],
            _ => vec![],
        }
    }
}

/// preset-default, in svgo's order.
pub const PRESET_DEFAULT: &[&str] = &[
    "removeDoctype",
    "removeXMLProcInst",
    "removeComments",
    "removeDeprecatedAttrs",
    "removeMetadata",
    "removeEditorsNSData",
    "cleanupAttrs",
    "mergeStyles",
    "inlineStyles",
    "minifyStyles",
    "cleanupIds",
    "removeUselessDefs",
    "cleanupNumericValues",
    "convertColors",
    "removeUnknownsAndDefaults",
    "removeNonInheritableGroupAttrs",
    "removeUselessStrokeAndFill",
    "cleanupEnableBackground",
    "removeHiddenElems",
    "removeEmptyText",
    "convertShapeToPath",
    "convertEllipseToCircle",
    "moveElemsAttrsToGroup",
    "moveGroupAttrsToElems",
    "collapseGroups",
    "convertPathData",
    "convertTransform",
    "removeEmptyAttrs",
    "removeEmptyContainers",
    "mergePaths",
    "removeUnusedNS",
    "sortAttrs",
    "sortDefsChildren",
    "removeDesc",
];

pub fn get(name: &str) -> Option<PluginFn> {
    Some(match name {
        "removeDoctype" => basic::remove_doctype,
        "removeXMLProcInst" => basic::remove_xml_proc_inst,
        "removeComments" => basic::remove_comments,
        "removeDeprecatedAttrs" => basic::remove_deprecated_attrs,
        "removeMetadata" => basic::remove_metadata,
        "removeEditorsNSData" => basic::remove_editors_ns_data,
        "cleanupAttrs" => basic::cleanup_attrs,
        "mergeStyles" => basic::merge_styles,
        "inlineStyles" => inline_styles::inline_styles,
        "minifyStyles" => minify_styles::minify_styles,
        "cleanupIds" => cleanup_ids::cleanup_ids,
        "removeUselessDefs" => basic::remove_useless_defs,
        "cleanupNumericValues" => cleanup_numeric_values::cleanup_numeric_values,
        "convertColors" => convert_colors::convert_colors,
        "removeUnknownsAndDefaults" => remove_unknowns_and_defaults::remove_unknowns_and_defaults,
        "removeNonInheritableGroupAttrs" => basic::remove_non_inheritable_group_attrs,
        "removeUselessStrokeAndFill" => {
            remove_useless_stroke_and_fill::remove_useless_stroke_and_fill
        }
        "cleanupEnableBackground" => cleanup_enable_background::cleanup_enable_background,
        "removeHiddenElems" => remove_hidden_elems::remove_hidden_elems,
        "removeEmptyText" => basic::remove_empty_text,
        "convertShapeToPath" => convert_shape_to_path::convert_shape_to_path,
        "convertEllipseToCircle" => basic::convert_ellipse_to_circle,
        "moveElemsAttrsToGroup" => move_attrs::move_elems_attrs_to_group,
        "moveGroupAttrsToElems" => move_attrs::move_group_attrs_to_elems,
        "collapseGroups" => collapse_groups::collapse_groups,
        "convertTransform" => convert_transform::convert_transform,
        "removeEmptyAttrs" => basic::remove_empty_attrs,
        "removeEmptyContainers" => basic::remove_empty_containers,
        "mergePaths" => merge_paths::merge_paths,
        "removeUnusedNS" => basic::remove_unused_ns,
        "sortAttrs" => basic::sort_attrs,
        "sortDefsChildren" => basic::sort_defs_children,
        "removeDesc" => basic::remove_desc,
        _ => return None,
    })
}

/// Invoke a plugin or preset by name with already-merged params.
pub fn invoke(name: &str, doc: &mut Doc, params: &Json, multipass_count: usize) {
    if name == "preset-default" {
        let mut global = Json::Obj(vec![]);
        if let Some(fp) = params.get("floatPrecision") {
            global.merge(&Json::Obj(vec![("floatPrecision".into(), fp.clone())]));
        }
        let overrides = params.get("overrides");
        for plugin in PRESET_DEFAULT {
            // plugins not ported yet are skipped until their commit lands
            let Some(f) = get(plugin) else {
                continue;
            };
            let over = overrides.and_then(|o| o.get(plugin));
            if over == Some(&Json::Bool(false)) {
                continue;
            }
            let mut p = Json::Obj(vec![]);
            p.merge(&global);
            if let Some(o) = over {
                p.merge(o);
            }
            f(
                doc,
                &Params {
                    json: &p,
                    multipass_count,
                },
            );
            if let Some(e) = crate::take_crash() {
                doc.error.get_or_insert(e);
            }
            if doc.error.is_some() {
                return;
            }
        }
        return;
    }
    if let Some(f) = get(name) {
        f(
            doc,
            &Params {
                json: params,
                multipass_count,
            },
        );
        if let Some(e) = crate::take_crash() {
            doc.error.get_or_insert(e);
        }
    }
}
