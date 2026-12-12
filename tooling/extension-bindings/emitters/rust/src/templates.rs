//! The files under `templates/`, built into the binary, and their `{{name}}`
//! placeholders, and the crate's `Cargo.toml` filled from them. A placeholder
//! alone on its line replaces the whole line, so an empty value removes the line.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

use crate::diagnostics::{Error, Result, fail};
use crate::examples;
use crate::metadata::header;
use crate::plan::EmissionPlan;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{(\w+)\}\}").unwrap());
static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[ \t]*\{\{(\w+)\}\}\n").unwrap());

const TEMPLATES: &[(&str, &str)] = &[
    (
        "Cargo.toml.tmpl",
        include_str!("../templates/Cargo.toml.tmpl"),
    ),
    ("lib.rs.tmpl", include_str!("../templates/lib.rs.tmpl")),
    (
        "json_value.rs.tmpl",
        include_str!("../templates/json_value.rs.tmpl"),
    ),
];

/// The text of a template, or `RCR4001`.
pub fn read(name: &str) -> Result<&'static str> {
    TEMPLATES
        .iter()
        .find(|(template, _)| *template == name)
        .map(|(_, text)| *text)
        .ok_or_else(|| {
            fail(
                "toolchain",
                "RCR4001",
                name,
                format!("template '{name}' cannot be read"),
            )
        })
}

fn replace(
    pattern: &Regex,
    text: &str,
    template: &str,
    variables: &BTreeMap<&str, String>,
) -> Result<String> {
    let mut missing: Option<Error> = None;
    let result = pattern.replace_all(text, |captures: &Captures<'_>| {
        let key = &captures[1];
        match variables.get(key) {
            Some(value) => value.clone(),
            None => {
                missing.get_or_insert_with(|| {
                    fail(
                        "toolchain",
                        "RCR4001",
                        template,
                        format!("template placeholder '{{{{{key}}}}}' has no value"),
                    )
                });
                String::new()
            }
        }
    });
    match missing {
        Some(error) => Err(error),
        None => Ok(result.into_owned()),
    }
}

/// Fills a template. A value for a placeholder alone on its line supplies whole
/// lines, including their line ends.
pub fn fill(template: &str, variables: &BTreeMap<&str, String>) -> Result<String> {
    let text = read(template)?;
    let lines = replace(&LINE, text, template, variables)?;
    replace(&PLACEHOLDER, &lines, template, variables)
}

/// The registry summary: the first prose paragraph of the root extension
/// description, or a fixed text, because crates.io requires a description.
pub fn description(plan: &EmissionPlan) -> String {
    let summary = examples::summary(&plan.package_description);
    if summary.is_empty() {
        format!(
            "Runtime Conditions Rust bindings: {}",
            plan.target.crate_name
        )
    } else {
        summary
    }
}

/// Whether the crate has a README.
pub fn has_readme(plan: &EmissionPlan) -> bool {
    !plan.package_description.trim().is_empty()
}

/// The `Cargo.toml` text.
pub fn cargo_toml(plan: &EmissionPlan, model: &Value) -> Result<String> {
    let target = &plan.target;
    let mut dependencies: Vec<(&str, String)> = target
        .dependencies
        .iter()
        .map(|item| {
            let range = item
                .version_range
                .clone()
                .unwrap_or_else(|| format!("^{}", item.version));
            (item.crate_name.as_str(), range)
        })
        .collect();
    dependencies.sort();
    let dependency_lines = if dependencies.is_empty() {
        String::new()
    } else {
        let mut text = String::from("\n[dependencies]\n");
        for (name, range) in dependencies {
            text.push_str(&format!("{name} = {}\n", toml_string(&range)));
        }
        text
    };
    let publish = match (&target.publication_mode[..], &target.registry_id) {
        ("registry", Some(registry)) => format!("[{}]", toml_string(registry)),
        _ => "false".to_owned(),
    };
    let readme = if has_readme(plan) {
        "readme = \"README.md\"\n".to_owned()
    } else {
        String::new()
    };
    let variables = BTreeMap::from([
        ("header", header(model)),
        ("crateName", target.crate_name.clone()),
        ("version", target.version.clone()),
        ("minimumRustVersion", target.minimum_rust_version.clone()),
        ("description", toml_escape(&description(plan))),
        ("repositoryUrl", toml_escape(&target.repository_url)),
        ("readme", readme),
        ("publish", publish),
        ("libName", target.lib_name.clone()),
        ("dependencies", dependency_lines),
    ]);
    fill("Cargo.toml.tmpl", &variables)
}

/// The body of a TOML basic string, with `"`, `\`, and control characters escaped.
pub fn toml_escape(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            '\u{8}' => result.push_str("\\b"),
            '\u{c}' => result.push_str("\\f"),
            character if character.is_control() => {
                result.push_str(&format!("\\u{:04X}", character as u32))
            }
            character => result.push(character),
        }
    }
    result
}

/// A TOML basic string.
pub fn toml_string(value: &str) -> String {
    format!("\"{}\"", toml_escape(value))
}
