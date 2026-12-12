//! Loading the normalized binding model, its schema validation, and small
//! helpers to read it.

use std::path::Path;

use jsonschema::Validator;
use serde_json::{Map, Value};

use crate::diagnostics::{Result, fail_at, model_error};
use crate::yamlio;

pub const API: &str = "runtimeconditions.io/binding-model/v1alpha1";
pub const KIND: &str = "RuntimeConditionsBindingModel";

const MODEL_SCHEMA: &str =
    include_str!("../../../model/runtimeconditions.binding-model.schema.yaml");

/// A schema's text: the file named by `variable` when set, else the built-in copy.
pub(crate) fn schema_text(variable: &str, built_in: &str) -> std::io::Result<String> {
    match std::env::var_os(variable) {
        Some(path) if !path.is_empty() => std::fs::read_to_string(Path::new(&path)),
        _ => Ok(built_in.to_owned()),
    }
}

/// Builds a draft 2020-12 validator with format checks from schema YAML text.
pub fn validator(schema: &str) -> Option<Validator> {
    let value = yamlio::parse_lenient(schema)?;
    jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(&value)
        .ok()
}

/// The binding-model schema validator. `RC_BINDING_MODEL_SCHEMA` names another file.
pub fn model_validator() -> Result<Validator> {
    let unavailable = || model_error("RCR1003", "model", "model schema is unavailable");
    let source = schema_text("RC_BINDING_MODEL_SCHEMA", MODEL_SCHEMA).map_err(|_| unavailable())?;
    validator(&source).ok_or_else(unavailable)
}

/// One schema failure: the instance JSON Pointer, the keyword, the property the
/// keyword names (a missing or an unknown one), and the message.
#[derive(Clone, Debug)]
pub struct Failure {
    pub pointer: String,
    pub keyword: String,
    pub property: String,
    pub message: String,
}

/// Every failure of `value` against `validator`.
pub fn failures(validator: &Validator, value: &Value) -> Vec<Failure> {
    use jsonschema::error::ValidationErrorKind;
    let mut result = Vec::new();
    for error in validator.iter_errors(value) {
        let pointer = error.instance_path().to_string();
        let keyword = error.kind().keyword().to_owned();
        let message = error.to_string();
        let properties = match error.kind() {
            ValidationErrorKind::Required { property } => {
                vec![property.as_str().unwrap_or_default().to_owned()]
            }
            ValidationErrorKind::AdditionalProperties { unexpected } => unexpected.clone(),
            _ => vec![String::new()],
        };
        for property in properties {
            result.push(Failure {
                pointer: pointer.clone(),
                keyword: keyword.clone(),
                property,
                message: message.clone(),
            });
        }
    }
    result
}

/// A loaded binding model.
pub type Model = Value;

/// Checks the apiVersion and kind, then the model schema.
pub fn check(model: &Value) -> Result<()> {
    if model.get("apiVersion").and_then(Value::as_str) != Some(API) {
        return Err(fail_at(
            "model",
            "RCR1004",
            "model",
            "unsupported binding-model apiVersion",
            "/apiVersion",
        ));
    }
    if model.get("kind").and_then(Value::as_str) != Some(KIND) {
        return Err(fail_at(
            "model",
            "RCR1005",
            "model",
            "unsupported binding-model kind",
            "/kind",
        ));
    }
    let validator = model_validator()?;
    let mut failures = failures(&validator, model);
    failures.sort_by(|a, b| {
        a.pointer
            .cmp(&b.pointer)
            .then_with(|| a.message.cmp(&b.message))
    });
    if let Some(first) = failures.first() {
        return Err(fail_at(
            "model",
            "RCR1003",
            "model",
            first.message.clone(),
            &first.pointer,
        ));
    }
    Ok(())
}

/// Loads and checks a binding model file.
pub fn load(path: &Path) -> Result<Model> {
    let model = Value::Object(yamlio::load(path, true)?);
    check(&model)?;
    Ok(model)
}

/// The string at `key`, or "" when absent or not a string.
pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The string at `key`, when present.
pub fn optional<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The array at `key`, or an empty slice.
pub fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The object at `key`, when present.
pub fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    value.get(key).and_then(Value::as_object)
}

/// The model coordinate of an item: its provenance coordinate plus JSON Pointer.
pub fn location(item: &Value) -> String {
    let provenance = item.get("provenance").unwrap_or(&Value::Null);
    format!(
        "{}{}",
        text(provenance, "coordinate"),
        text(provenance, "jsonPointer")
    )
}

/// The root extension id.
pub fn root(model: &Value) -> &str {
    model
        .get("rootExtension")
        .map(|root| text(root, "id"))
        .unwrap_or("")
}

/// The vocabulary list at `key`.
pub fn vocabulary<'a>(model: &'a Value, key: &str) -> &'a [Value] {
    model
        .get("vocabulary")
        .map(|vocabulary| list(vocabulary, key))
        .unwrap_or(&[])
}

/// The description of the root extension, or "".
pub fn root_description(model: &Value) -> &str {
    let root = root(model);
    list(model, "extensions")
        .iter()
        .find(|item| text(item, "id") == root)
        .map(|item| text(item, "description"))
        .unwrap_or("")
}

/// The model digest recorded by the normalizer.
pub fn digest(model: &Value) -> &str {
    model
        .get("metadata")
        .map(|metadata| text(metadata, "semanticSha256"))
        .unwrap_or("")
}
