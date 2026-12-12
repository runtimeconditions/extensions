//! Plans of direct dependency crates, for examples that call a dependency's
//! declaration function: the same model planned with the dependency as root
//! gives the dependency crate's names.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::model::{list, text};
use crate::plan::{self, EmissionPlan};
use crate::target::{Dependency, PackageTarget};

/// Narrows a binding model to the closure of one of its extensions, with that
/// extension as root.
pub fn dependency_model(model: &Value, extension: &str) -> Option<Value> {
    let extensions = list(model, "extensions");
    let root = extensions
        .iter()
        .find(|item| text(item, "id") == extension)?;
    let mut closure = BTreeSet::new();
    let mut pending = vec![extension.to_owned()];
    while let Some(id) = pending.pop() {
        let Some(item) = extensions.iter().find(|item| text(item, "id") == id) else {
            continue;
        };
        if !closure.insert(id) {
            continue;
        }
        pending.extend(
            list(item, "dependencies")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    let vocabulary = model
        .get("vocabulary")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let owned = |items: &[Value]| -> Value {
        Value::Array(
            items
                .iter()
                .filter(|item| closure.contains(text(item, "owner")))
                .cloned()
                .collect(),
        )
    };
    let declarations: Vec<Value> = [
        list(&vocabulary, "ownedDeclarations"),
        list(&vocabulary, "importedDeclarations"),
    ]
    .concat();
    let mut narrowed_vocabulary: Map<String, Value> =
        vocabulary.as_object().cloned().unwrap_or_default();
    for key in [
        "owners",
        "interfaces",
        "conditionFields",
        "interfaceFields",
        "valueDomains",
    ] {
        if vocabulary.get(key).is_some() {
            narrowed_vocabulary.insert(key.to_owned(), owned(list(&vocabulary, key)));
        }
    }
    narrowed_vocabulary.insert(
        "ownedDeclarations".to_owned(),
        Value::Array(
            declarations
                .iter()
                .filter(|item| text(item, "owner") == extension)
                .cloned()
                .collect(),
        ),
    );
    narrowed_vocabulary.insert(
        "importedDeclarations".to_owned(),
        Value::Array(
            declarations
                .iter()
                .filter(|item| {
                    text(item, "owner") != extension && closure.contains(text(item, "owner"))
                })
                .cloned()
                .collect(),
        ),
    );
    let mut result = model.as_object().cloned().unwrap_or_default();
    result.insert(
        "rootExtension".to_owned(),
        json!({"id": text(root, "id"), "version": text(root, "version"), "semanticSha256": text(root, "semanticSha256")}),
    );
    result.insert(
        "extensions".to_owned(),
        Value::Array(
            extensions
                .iter()
                .filter(|item| closure.contains(text(item, "id")))
                .cloned()
                .collect(),
        ),
    );
    result.insert("vocabulary".to_owned(), Value::Object(narrowed_vocabulary));
    result.insert("schemas".to_owned(), owned(list(model, "schemas")));
    Some(Value::Object(result))
}

/// Plans the crate of a direct dependency extension, or `None` when it cannot be planned.
pub fn plan(plan: &EmissionPlan, model: &Value, extension: &str) -> Option<EmissionPlan> {
    let dependency = plan
        .target
        .dependencies
        .iter()
        .find(|item| item.extension == extension)?;
    let narrowed = dependency_model(model, extension)?;
    let direct: Vec<String> = list(&narrowed, "extensions")
        .iter()
        .find(|item| text(item, "id") == extension)
        .map(|item| {
            list(item, "dependencies")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let target = PackageTarget {
        package_key: dependency.crate_name.clone(),
        crate_name: dependency.crate_name.clone(),
        lib_name: dependency.lib_name.clone(),
        root_extension: extension.to_owned(),
        version: dependency.version.clone(),
        // The dependency's own providers only name its imports, which examples never use.
        dependencies: direct
            .iter()
            .enumerate()
            .map(|(index, item)| Dependency {
                extension: item.clone(),
                crate_name: format!("unresolved-{index}"),
                lib_name: format!("unresolved_{index}"),
                version: "0.0.0".to_owned(),
                version_range: None,
            })
            .collect(),
        ..plan.target.clone()
    };
    plan::build(&narrowed, &target).ok()
}
