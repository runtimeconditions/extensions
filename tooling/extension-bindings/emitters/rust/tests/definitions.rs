//! How model structures map to Rust types: definitions that are not objects
//! keep their resolved type, recursion is boxed, and each construct has its
//! fixed Rust form.

mod support;

use runtimeconditions_binding_emitter_rust::diagnostics::Error;
use runtimeconditions_binding_emitter_rust::plan;
use serde_json::{Value, json};

const CASE: &str = "06-recursive-reference";

fn with_pointer(base: &Value, pointer: &str) -> Value {
    let mut copy = base.clone();
    copy["jsonPointer"] = json!(pointer);
    copy
}

fn reference(base: &Value, pointer: &str, target: &str) -> Value {
    json!({"kind": "ref", "ref": format!("#/$defs/{target}"), "provenance": with_pointer(base, pointer)})
}

/// The recursive-reference model with extra definitions and `node` properties
/// that refer to them, plus any more that `extra` adds.
fn model_with_definitions(extra: impl FnOnce(&Value, &mut Vec<Value>, &mut Vec<Value>)) -> Value {
    let mut model = support::load_model(&support::model_path(CASE));
    let definitions = model["schemas"][0]["definitions"].as_array_mut().unwrap();
    let base = definitions[0]["provenance"].clone();
    let mut added = Vec::new();
    let mut properties = Vec::new();
    let mut definition = |name: &str, shape: Value| {
        let pointer = format!("/$defs/{name}");
        added.push(json!({"name": name, "jsonPointer": pointer, "shape": shape, "provenance": with_pointer(&base, &pointer)}));
    };
    definition(
        "label",
        json!({"kind": "scalar", "scalar": "string", "provenance": with_pointer(&base, "/$defs/label")}),
    );
    definition(
        "anything",
        json!({"kind": "any", "provenance": with_pointer(&base, "/$defs/anything")}),
    );
    definition("labelAlias", reference(&base, "/$defs/labelAlias", "label"));
    definition(
        "labelAliasAlias",
        reference(&base, "/$defs/labelAliasAlias", "labelAlias"),
    );
    let mut property = |name: &str, required: bool, shape: Value| {
        let pointer = format!("/$defs/node/properties/{name}");
        properties.push(json!({"name": name, "required": required, "shape": shape, "provenance": with_pointer(&base, &pointer)}));
    };
    property(
        "label",
        true,
        reference(&base, "/$defs/node/properties/label", "label"),
    );
    property(
        "anything",
        true,
        reference(&base, "/$defs/node/properties/anything", "anything"),
    );
    property(
        "chained",
        true,
        reference(&base, "/$defs/node/properties/chained", "labelAliasAlias"),
    );
    property(
        "labels",
        true,
        json!({
            "kind": "array",
            "items": reference(&base, "/$defs/node/properties/labels/items", "labelAlias"),
            "provenance": with_pointer(&base, "/$defs/node/properties/labels"),
        }),
    );
    // A node that refers to itself directly must be boxed.
    property(
        "parent",
        false,
        reference(&base, "/$defs/node/properties/parent", "node"),
    );
    extra(&base, &mut added, &mut properties);
    definitions.extend(added);
    definitions[0]["shape"]["properties"]
        .as_array_mut()
        .unwrap()
        .extend(properties);
    model
}

#[test]
fn scalar_any_and_chained_definitions_keep_their_resolved_types() {
    let model = model_with_definitions(|_, _, _| {});
    let package = support::package("definitions", "rc-definitions", model, &Default::default());
    support::check_package(&package, &support::work_directory("definitions"));
    let bindings = &package.files["src/bindings.rs"];
    for expected in [
        "use std::collections::BTreeMap;",
        "pub enum JsonValue {",
        "    pub label: String,\n",
        "    pub anything: JsonValue,\n",
        "    pub chained: String,\n",
        "    pub labels: Labels,\n",
        "    pub parent: Option<Box<NodeNode>>,\n",
        "pub struct Labels(pub Vec<String>);",
    ] {
        assert!(
            bindings.contains(expected),
            "missing {expected}:\n{bindings}"
        );
    }
    assert!(!bindings.contains("LabelAlias"), "{bindings}");
    support::workspace::check_crates("definitions-crates", &[package]);
}

#[test]
fn a_definition_that_only_refers_to_itself_is_rejected() {
    let model = model_with_definitions(|base, definitions, properties| {
        for (name, target) in [("loopA", "loopB"), ("loopB", "loopA")] {
            let pointer = format!("/$defs/{name}");
            definitions.push(json!({"name": name, "jsonPointer": pointer, "shape": reference(base, &pointer, target), "provenance": with_pointer(base, &pointer)}));
        }
        properties.push(json!({"name": "loop", "required": true, "shape": reference(base, "/$defs/node/properties/loop", "loopA"), "provenance": with_pointer(base, "/$defs/node/properties/loop")}));
    });
    let target = support::target_for("definitions", "rc-definitions", &model, &Default::default());
    let Err(Error::Diagnostic(diagnostic)) = plan::build(&model, &target) else {
        panic!("a reference loop must be rejected");
    };
    assert_eq!(diagnostic.code, "RCR1012");
    assert_eq!(
        diagnostic.message,
        "definition refers to itself without a structure"
    );
}

/// Each model construct has one Rust form: a declaration function and marker
/// trait per kind, structs, wrappers, newtypes for arrays and maps, `Variant<n>`
/// unions, and string domains as enums with `value()`.
#[test]
fn model_constructs_map_to_their_rust_forms() {
    let checks: &[(&str, &[&str])] = &[
        (
            "01-owned-kind-interface",
            &[
                "/// The value a declaration function returns. It holds no data.\n#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct Declaration(());\n",
                "pub trait ServiceField {\n    #[doc(hidden)]\n    fn rc_marker_df708e288bc034b7(&self);\n}\n",
                "pub fn service(fields: &[&dyn ServiceField]) -> Declaration {\n    let _ = fields;\n    Declaration(())\n}\n",
                "#[derive(Clone, Debug, PartialEq)]\npub struct Http {\n    pub endpoint: String,\n}\n\nimpl ServiceField for Http {\n    fn rc_marker_df708e288bc034b7(&self) {}\n}\n",
                "pub struct Region {\n    pub value: String,\n}\n",
            ],
        ),
        (
            "03-transitive-closure",
            &[
                "pub use rc_provider_transitive_closure_0::WorkerField;\npub use rc_provider_transitive_closure_0::worker;\n",
                "impl WorkerField for Command {\n    fn rc_marker_c26943345556b2d8(&self) {}\n}\n",
            ],
        ),
        (
            "06-recursive-reference",
            &[
                "#[derive(Clone, Debug, Default, PartialEq)]\npub struct InterfaceNode {}\n",
                "pub struct NodeChildren(pub Vec<NodeNode>);\n",
                "pub struct NodeNode {\n    pub name: String,\n    pub children: Option<NodeChildren>,\n}\n",
            ],
        ),
        (
            "07-object-alternatives",
            &[
                "#[derive(Clone, Debug, Default, PartialEq)]\npub struct Configuration {\n    pub command: Option<String>,\n    pub image: Option<String>,\n}\n",
            ],
        ),
        (
            "08-heterogeneous-union",
            &[
                "#[derive(Clone, Debug, PartialEq)]\npub enum TargetValue {\n    Variant1(TargetValueVariant1),\n    Variant2(String),\n}\n",
            ],
        ),
        (
            "09-collections-and-maps",
            &[
                "use std::collections::BTreeMap;\n",
                "pub struct EntriesValue(pub Vec<EntriesItem>);\n",
                "pub struct LabelsValue(pub BTreeMap<String, String>);\n",
                "pub struct TagsValue(pub Vec<String>);\n",
            ],
        ),
        (
            "10-scoped-domains-collisions",
            &[
                "#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]\npub enum HttpModeValue {\n",
                "impl HttpModeValue {\n    /// The value this member stands for.\n    pub const fn value(self) -> &'static str {\n        match self {\n",
            ],
        ),
        (
            "11-source-name-preservation",
            &[
                "pub struct ApiUrl {",
                "pub struct Café {",
                "pub struct HttpServer2Url {}",
                "pub struct Patch9 {",
            ],
        ),
    ];
    let packages = support::conformance_packages();
    for (case, expected) in checks {
        let text = &packages
            .iter()
            .find(|package| package.crate_name == support::conformance_crate(case))
            .unwrap()
            .files["src/bindings.rs"];
        assert!(
            text.contains("\n#![allow(clippy::enum_variant_names)] // Variant<n> names and domain values\n#![allow(clippy::large_enum_variant)] // union payload sizes come from the model\n#![allow(clippy::doc_lazy_continuation)] // descriptions are extension text\n"),
            "{case}: lint allow list"
        );
        for item in *expected {
            assert!(text.contains(item), "{case}: missing\n{item}\nin\n{text}");
        }
    }
}
