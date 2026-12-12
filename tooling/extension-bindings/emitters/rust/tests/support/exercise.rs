//! Exercise crates: code that builds every type, enum member, newtype, union
//! variant, and optional field of a generated crate, and calls every
//! declaration function.

use runtimeconditions_binding_emitter_rust::plan::{
    EmissionPlan, JSON_VALUE, Kind, TypeExpr, TypePlan,
};

/// How deep values nest before optional fields become `None` and lists empty.
const DEPTH: usize = 3;

struct Builder<'a> {
    plan: &'a EmissionPlan,
}

impl Builder<'_> {
    fn expression(&self, expression: &TypeExpr, depth: usize) -> String {
        match expression.kind.as_str() {
            "string" => "\"text\".to_owned()".to_owned(),
            "boolean" => "true".to_owned(),
            "integer" => "1".to_owned(),
            "number" => "1.5".to_owned(),
            "null" => "()".to_owned(),
            "any" => format!("{JSON_VALUE}::Null"),
            "array" if depth >= DEPTH => "Vec::new()".to_owned(),
            "array" => format!("vec![{}]", self.expression(&expression.args[0], depth + 1)),
            "map" if depth >= DEPTH => "BTreeMap::new()".to_owned(),
            "map" => format!(
                "BTreeMap::from([(\"key\".to_owned(), {})])",
                self.expression(&expression.args[0], depth + 1)
            ),
            _ => {
                let item = self
                    .plan
                    .type_of(expression)
                    .unwrap_or_else(|| panic!("no type for {expression:?}"));
                self.named(item, depth + 1, 0)
            }
        }
    }

    /// A value of a named type; for a union, of the given variant.
    fn named(&self, item: &TypePlan, depth: usize, variant: usize) -> String {
        match item.kind {
            Kind::Enum => format!("{}::{}", item.name, item.members[0].name),
            Kind::Object => {
                let fields: Vec<String> = item
                    .fields
                    .iter()
                    .map(|field| {
                        if !field.required && depth >= DEPTH {
                            return format!("{}: None", field.name);
                        }
                        let mut value = self.expression(&field.expr, depth);
                        if field.boxed {
                            value = format!("Box::new({value})");
                        }
                        if !field.required {
                            value = format!("Some({value})");
                        }
                        format!("{}: {value}", field.name)
                    })
                    .collect();
                if fields.is_empty() {
                    format!("{} {{}}", item.name)
                } else {
                    format!("{} {{ {} }}", item.name, fields.join(", "))
                }
            }
            Kind::Alias => {
                let expression = item.expression.as_ref().unwrap();
                if expression.kind == "union" {
                    let mut value = self.expression(&expression.args[variant], depth);
                    if item.boxed_variants.get(variant).copied().unwrap_or(false) {
                        value = format!("Box::new({value})");
                    }
                    format!("{}::Variant{}({value})", item.name, variant + 1)
                } else {
                    format!("{}({})", item.name, self.expression(expression, depth))
                }
            }
        }
    }
}

/// The source of an exercise crate's `lib.rs` for a generated crate.
pub fn source(plan: &EmissionPlan) -> String {
    let builder = Builder { plan };
    let mut lines = vec![
        "//! Builds every type of the crate under test and calls every declaration.".to_owned(),
        "#![allow(unused_imports, clippy::redundant_clone, clippy::approx_constant)]".to_owned(),
        String::new(),
        "use std::collections::BTreeMap;".to_owned(),
        String::new(),
        format!("use {}::*;", plan.target.lib_name),
        String::new(),
        "/// Runs every check.".to_owned(),
        "pub fn run() {".to_owned(),
    ];
    for item in &plan.types {
        match item.kind {
            Kind::Enum => {
                for member in &item.members {
                    let value =
                        runtimeconditions_binding_emitter_rust::source::rust_string(&member.value);
                    lines.push(format!(
                        "    assert_eq!({}::{}.value(), {value});",
                        item.name, member.name
                    ));
                }
            }
            Kind::Alias if item.alias_kind() == "union" => {
                for variant in 0..item.expression.as_ref().unwrap().args.len() {
                    let value = builder.named(item, 0, variant);
                    lines.push(format!("    let value: {} = {value};", item.name));
                    lines.push("    assert_eq!(value.clone(), value);".to_owned());
                }
            }
            _ => {
                let value = builder.named(item, 0, 0);
                lines.push(format!("    let value: {} = {value};", item.name));
                lines.push("    assert_eq!(value.clone(), value);".to_owned());
                if item.derives_default() {
                    lines.push(format!("    let _ = {}::default();", item.name));
                }
            }
        }
    }
    if plan.uses_any {
        lines.push(format!(
            "    let value = {JSON_VALUE}::Object(BTreeMap::from([(\"key\".to_owned(), {JSON_VALUE}::Array(vec![{JSON_VALUE}::Null, {JSON_VALUE}::Bool(true), {JSON_VALUE}::Integer(1), {JSON_VALUE}::Number(1.5), {JSON_VALUE}::String(\"text\".to_owned())]))]));"
        ));
        lines.push("    assert_eq!(value.clone(), value);".to_owned());
    }
    let mut functions: Vec<(String, String)> = plan
        .declarations
        .iter()
        .map(|item| (item.function.clone(), item.protocol.clone()))
        .chain(
            plan.imported
                .iter()
                .map(|item| (item.function.clone(), item.protocol.clone())),
        )
        .collect();
    functions.sort();
    functions.dedup();
    for (function, protocol) in functions {
        let parts: Vec<String> = plan
            .types
            .iter()
            .filter(|item| {
                item.marker
                    .as_ref()
                    .is_some_and(|marker| marker.protocol == protocol)
            })
            .map(|item| format!("&{}", builder.named(item, 0, 0)))
            .collect();
        lines.push(format!("    let _ = {function}(&[{}]);", parts.join(", ")));
    }
    lines.push("}".to_owned());
    lines.push(String::new());
    lines.push("#[test]".to_owned());
    lines.push("fn exercise() {".to_owned());
    lines.push("    run();".to_owned());
    lines.push("}".to_owned());
    lines.join("\n") + "\n"
}
