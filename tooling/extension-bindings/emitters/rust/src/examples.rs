//! Extension descriptions split into prose and ```` ```condition ```` examples,
//! and each example rendered as the declaration call that produces it. An
//! example that cannot be rendered is shown as Profile YAML instead.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value};

use crate::dependencies;
use crate::model::{self, list, optional, text};
use crate::plan::{EmissionPlan, Kind, TypeExpr, TypePlan};
use crate::source::{Node, rust_string, version_compare};
use crate::yamlio;

/// The fence of an example Condition in extension descriptions.
pub const CONDITION_FENCE: &str = "condition";

/// A piece of a description: prose, or an example Condition with its source.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Prose(String),
    Condition { source: String, condition: Value },
}

/// Removes the indentation all non-blank lines share.
pub fn dedent(text: &str) -> String {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let common = text
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .map(indent)
        .min()
        .unwrap_or(0);
    text.split('\n')
        .map(|line| &line[common.min(indent(line))..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// Splits a description into prose and example Conditions. An example that is
/// not a YAML mapping stays in the prose as a `yaml` block.
pub fn split(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut prose: Vec<String> = Vec::new();
    let mut example: Option<Vec<String>> = None;
    fn flush(segments: &mut Vec<Segment>, prose: &mut Vec<String>) {
        let joined = prose.join("\n").trim().to_owned();
        if !joined.is_empty() {
            segments.push(Segment::Prose(joined));
        }
        prose.clear();
    }
    let fence = format!("```{CONDITION_FENCE}");
    for line in text.split('\n') {
        let trimmed = line.trim();
        match &mut example {
            None if trimmed == fence => {
                flush(&mut segments, &mut prose);
                example = Some(Vec::new());
            }
            Some(lines) if trimmed == "```" => {
                let source = lines.join("\n");
                match yamlio::parse_lenient(&dedent(&source)) {
                    Some(condition @ Value::Object(_)) => {
                        flush(&mut segments, &mut prose);
                        segments.push(Segment::Condition { source, condition });
                    }
                    _ => {
                        prose.push("```yaml".to_owned());
                        prose.push(source);
                        prose.push("```".to_owned());
                    }
                }
                example = None;
            }
            Some(lines) => lines.push(line.to_owned()),
            None => prose.push(line.to_owned()),
        }
    }
    if let Some(lines) = example {
        prose.push(fence);
        prose.extend(lines);
    }
    flush(&mut segments, &mut prose);
    segments
}

/// The first prose paragraph of a description, on one line.
pub fn summary(text: &str) -> String {
    for segment in split(text) {
        if let Segment::Prose(prose) = segment {
            let paragraph = paragraphs(&prose).into_iter().next().unwrap_or_default();
            return paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    String::new()
}

/// Splits text into paragraphs at blank lines.
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            if !current.is_empty() {
                result.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        result.push(current.join("\n"));
    }
    result
}

/// Prose of a description on one line, without examples.
pub fn flat(text: &str) -> String {
    split(text)
        .into_iter()
        .filter_map(|segment| match segment {
            Segment::Prose(prose) => Some(prose),
            Segment::Condition { .. } => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The width examples are laid out in: doc comments add `/// ` and up to one indent.
pub const WIDTH: usize = 92;

/// A rendered example: its `use` lines and its code.
#[derive(Clone, Debug, PartialEq)]
pub struct Rendered {
    pub imports: Vec<String>,
    pub code: String,
}

impl Rendered {
    /// The example as lines of Rust: imports, a blank line, and the code.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.imports.clone();
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(self.code.split('\n').map(str::to_owned));
        lines
    }
}

/// Names an example uses, per library, and whether it uses `BTreeMap`.
#[derive(Default)]
struct Imports {
    names: BTreeMap<String, BTreeSet<String>>,
    btree_map: bool,
}

impl Imports {
    fn lines(&self) -> Vec<String> {
        let mut items: Vec<String> = self
            .names
            .iter()
            .map(|(library, names)| {
                let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
                names.sort_by(|a, b| version_compare(a, b));
                if names.len() == 1 {
                    return format!("use {library}::{};", names[0]);
                }
                let line = format!("use {library}::{{{}}};", names.join(", "));
                if line.chars().count() <= WIDTH {
                    return line;
                }
                // rustfmt's mixed layout: the names packed on indented lines.
                let mut lines = vec![format!("use {library}::{{")];
                let mut current = String::new();
                for name in names {
                    let piece = format!("{name},");
                    if !current.is_empty()
                        && current.chars().count() + 1 + piece.chars().count() > WIDTH
                    {
                        lines.push(std::mem::take(&mut current));
                    }
                    if current.is_empty() {
                        current = format!("    {piece}");
                    } else {
                        current = format!("{current} {piece}");
                    }
                }
                lines.push(current);
                lines.push("};".to_owned());
                lines.join("\n")
            })
            .collect();
        if self.btree_map {
            items.push("use std::collections::BTreeMap;".to_owned());
        }
        items.sort_by(|a, b| version_compare(a, b));
        items
            .iter()
            .flat_map(|item| item.split('\n').map(str::to_owned))
            .collect()
    }
}

struct Failed;

type Attempt<T> = std::result::Result<T, Failed>;

struct Renderer<'a> {
    plan: &'a EmissionPlan,
    model: &'a Value,
    types: HashMap<&'a str, &'a TypePlan>,
}

impl<'a> Renderer<'a> {
    fn new(plan: &'a EmissionPlan, model: &'a Value) -> Self {
        Renderer {
            plan,
            model,
            types: plan
                .types
                .iter()
                .map(|item| (item.name.as_str(), item))
                .collect(),
        }
    }

    fn use_name(&self, imports: &mut Imports, name: &str) {
        imports
            .names
            .entry(self.plan.target.lib_name.clone())
            .or_default()
            .insert(name.to_owned());
    }

    fn string(value: &str) -> Node {
        Node::atom(format!("{}.to_owned()", rust_string(value)))
    }

    fn untyped(&self, imports: &mut Imports, value: &Value) -> Attempt<Node> {
        self.use_name(imports, crate::plan::JSON_VALUE);
        Ok(match value {
            Value::Null => Node::atom("JsonValue::Null"),
            Value::Bool(flag) => {
                Node::call("JsonValue::Bool(", vec![Node::atom(flag.to_string())], ")")
            }
            Value::Number(number) if number.is_i64() => Node::call(
                "JsonValue::Integer(",
                vec![Node::atom(number.to_string())],
                ")",
            ),
            Value::Number(number) => Node::call(
                "JsonValue::Number(",
                vec![float(number.as_f64().ok_or(Failed)?)?],
                ")",
            ),
            Value::String(item) => Node::call("JsonValue::String(", vec![Self::string(item)], ")"),
            Value::Array(items) => {
                let items = items
                    .iter()
                    .map(|item| self.untyped(imports, item))
                    .collect::<Attempt<Vec<_>>>()?;
                Node::call(
                    "JsonValue::Array(",
                    vec![Node::call("vec![", items, "]")],
                    ")",
                )
            }
            Value::Object(entries) => {
                imports.btree_map = true;
                let mut pairs = Vec::new();
                for (key, item) in entries {
                    pairs.push(Node::call(
                        "(",
                        vec![Self::string(key), self.untyped(imports, item)?],
                        ")",
                    ));
                }
                Node::call("JsonValue::Object(", vec![map_node(pairs)], ")")
            }
        })
    }

    fn value(&self, imports: &mut Imports, expression: &TypeExpr, value: &Value) -> Attempt<Node> {
        match expression.kind.as_str() {
            "string" => value.as_str().map(Self::string).ok_or(Failed),
            "boolean" => value
                .as_bool()
                .map(|flag| Node::atom(flag.to_string()))
                .ok_or(Failed),
            "integer" => value
                .as_i64()
                .map(|number| Node::atom(number.to_string()))
                .ok_or(Failed),
            "number" => float(value.as_f64().ok_or(Failed)?),
            "null" => value.is_null().then(|| Node::atom("()")).ok_or(Failed),
            "any" => self.untyped(imports, value),
            _ => {
                let name = self.plan.names.get(&expression.key).ok_or(Failed)?;
                self.named(imports, name, value)
            }
        }
    }

    fn boxed(node: Node, boxed: bool) -> Node {
        if boxed {
            Node::call("Box::new(", vec![node], ")")
        } else {
            node
        }
    }

    fn named(&self, imports: &mut Imports, name: &str, value: &Value) -> Attempt<Node> {
        let item = *self.types.get(name).ok_or(Failed)?;
        match item.kind {
            Kind::Enum => {
                let wanted = value.as_str().ok_or(Failed)?;
                let member = item
                    .members
                    .iter()
                    .find(|member| member.value == wanted)
                    .ok_or(Failed)?;
                self.use_name(imports, name);
                Ok(Node::atom(format!("{name}::{}", member.name)))
            }
            Kind::Alias => {
                let expression = item.expression.as_ref().ok_or(Failed)?;
                match expression.kind.as_str() {
                    "array" => {
                        let items = value.as_array().ok_or(Failed)?;
                        let items = items
                            .iter()
                            .map(|entry| self.value(imports, &expression.args[0], entry))
                            .collect::<Attempt<Vec<_>>>()?;
                        self.use_name(imports, name);
                        Ok(Node::call(
                            format!("{name}("),
                            vec![Node::call("vec![", items, "]")],
                            ")",
                        ))
                    }
                    "map" => {
                        let entries = value.as_object().ok_or(Failed)?;
                        let mut pairs = Vec::new();
                        for (key, entry) in entries {
                            pairs.push(Node::call(
                                "(",
                                vec![
                                    Self::string(key),
                                    self.value(imports, &expression.args[0], entry)?,
                                ],
                                ")",
                            ));
                        }
                        imports.btree_map = true;
                        self.use_name(imports, name);
                        Ok(Node::call(format!("{name}("), vec![map_node(pairs)], ")"))
                    }
                    _ => {
                        for (index, variant) in expression.args.iter().enumerate() {
                            let mut attempt = Imports::default();
                            if let Ok(node) = self.value(&mut attempt, variant, value) {
                                merge(imports, attempt);
                                self.use_name(imports, name);
                                let boxed =
                                    item.boxed_variants.get(index).copied().unwrap_or(false);
                                return Ok(Node::call(
                                    format!("{name}::Variant{}(", index + 1),
                                    vec![Self::boxed(node, boxed)],
                                    ")",
                                ));
                            }
                        }
                        Err(Failed)
                    }
                }
            }
            Kind::Object => self.object(imports, item, value),
        }
    }

    fn object(&self, imports: &mut Imports, item: &TypePlan, value: &Value) -> Attempt<Node> {
        let object = value.as_object().ok_or(Failed)?;
        let known =
            |key: &str| key == "type" || item.fields.iter().any(|field| field.source_name == key);
        if object.keys().any(|key| !known(key)) {
            return Err(Failed);
        }
        let mut fields = Vec::new();
        let mut absent = false;
        for field in &item.fields {
            match object.get(&field.source_name) {
                Some(entry) => {
                    let node = Self::boxed(self.value(imports, &field.expr, entry)?, field.boxed);
                    let node = if field.required {
                        node
                    } else {
                        Node::call("Some(", vec![node], ")")
                    };
                    fields.push((field.name.clone(), node));
                }
                None if field.required => return Err(Failed),
                None if item.derives_default() => absent = true,
                None => fields.push((field.name.clone(), Node::atom("None"))),
            }
        }
        self.use_name(imports, &item.name);
        Ok(Node::Struct {
            name: item.name.clone(),
            fields,
            rest: absent,
        })
    }

    /// The declaration-field type for an interface or condition field root.
    fn root(&self, kind: &str, interface_type: &str, source_name: &str) -> Option<&'a TypePlan> {
        let schemas: HashMap<&str, &Value> = list(self.model, "schemas")
            .iter()
            .map(|item| (text(item, "coordinate"), item))
            .collect();
        let mut best: Option<&TypePlan> = None;
        let mut best_exact = false;
        for item in &self.plan.types {
            let Some(schema) = schemas.get(item.schema_coordinate.as_str()) else {
                continue;
            };
            if !item.is_declaration_field || item.source_name != source_name {
                continue;
            }
            let schema_kind = optional(schema, "kind").unwrap_or_else(|| text(schema, "id"));
            let scoped = schema.get("interfaceType").is_some();
            if schema_kind != kind || (scoped && text(schema, "interfaceType") != interface_type) {
                continue;
            }
            if best.is_none() || (scoped && !best_exact) {
                best = Some(item);
                best_exact = scoped;
            }
        }
        best
    }

    fn declaration(&self, kind: &str) -> Option<&'a crate::plan::DeclarationPlan> {
        self.plan.declarations.iter().find(|item| item.kind == kind)
    }

    /// Renders a Condition as a declaration call. Values come from this crate
    /// first, then from the dependency crate that declares the kind.
    fn condition(
        &self,
        imports: &mut Imports,
        condition: &Map<String, Value>,
        dependency: Option<&Renderer<'_>>,
    ) -> Attempt<Node> {
        let kind = condition.get("kind").and_then(Value::as_str).unwrap_or("");
        let (declaration, declarer): (_, &Renderer<'_>) = match (self.declaration(kind), dependency)
        {
            (Some(found), _) => (found, self),
            (None, Some(other)) => (other.declaration(kind).ok_or(Failed)?, other),
            (None, None) => return Err(Failed),
        };
        let sources: Vec<&Renderer<'_>> = if std::ptr::eq(declarer, self) {
            vec![self]
        } else {
            vec![self, declarer]
        };
        let render = |imports: &mut Imports,
                      interface_type: &str,
                      key: &str,
                      value: &Value|
         -> Attempt<Node> {
            for source in &sources {
                let Some(item) = source.root(kind, interface_type, key) else {
                    continue;
                };
                let single = item.fields.len() == 1 && item.fields[0].source_name == "value";
                let node = if single && !value.is_object() {
                    let mut wrapper = Map::new();
                    wrapper.insert("value".to_owned(), value.clone());
                    source.object(imports, item, &Value::Object(wrapper))?
                } else {
                    source.object(imports, item, value)?
                };
                return Ok(Node::Prefix("&".to_owned(), Box::new(node)));
            }
            Err(Failed)
        };
        let mut arguments = Vec::new();
        let interface = condition.get("interface");
        let interface_type = interface
            .and_then(|item| item.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(interface) = interface {
            arguments.push(render(imports, interface_type, interface_type, interface)?);
        }
        let mut keys: Vec<&String> = condition.keys().collect();
        keys.sort();
        for key in keys {
            if matches!(key.as_str(), "kind" | "interface" | "name") {
                continue;
            }
            arguments.push(render(imports, interface_type, key, &condition[key])?);
        }
        declarer.use_name(imports, &declaration.function);
        Ok(Node::call(
            format!("{}(", declaration.function),
            vec![Node::call("&[", arguments, "]")],
            ");",
        ))
    }
}

fn merge(into: &mut Imports, from: Imports) {
    for (library, names) in from.names {
        into.names.entry(library).or_default().extend(names);
    }
    into.btree_map |= from.btree_map;
}

fn map_node(pairs: Vec<Node>) -> Node {
    Node::call("BTreeMap::from(", vec![Node::call("[", pairs, "]")], ")")
}

fn float(number: f64) -> Attempt<Node> {
    if !number.is_finite() {
        return Err(Failed);
    }
    let text = format!("{number:?}");
    Ok(Node::atom(if text.contains(['.', 'e', 'E']) {
        text
    } else {
        format!("{text}.0")
    }))
}

/// The declaration-field type of an interface or condition field root.
pub fn root_type<'a>(
    plan: &'a EmissionPlan,
    model: &'a Value,
    kind: &str,
    interface_type: &str,
    source: &str,
) -> Option<&'a TypePlan> {
    Renderer::new(plan, model).root(kind, interface_type, source)
}

/// A root-owned, documented condition field and the type that sets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDoc {
    pub name: String,
    pub kind: String,
    pub interface_type: String,
    pub path: String,
    pub description: String,
}

/// The documented condition fields of the root extension, in type-name order.
pub fn condition_field_docs(plan: &EmissionPlan, model: &Value) -> Vec<FieldDoc> {
    let root = model::root(model);
    let renderer = Renderer::new(plan, model);
    let mut result = Vec::new();
    for field in model::vocabulary(model, "conditionFields") {
        let description = text(field, "description");
        if text(field, "owner") != root || description.trim().is_empty() {
            continue;
        }
        let segments = list(field, "segments");
        let source = segments
            .last()
            .map(|segment| text(segment, "name"))
            .unwrap_or_else(|| text(field, "path"));
        let interface_type = text(field, "interfaceType");
        if let Some(item) = renderer.root(text(field, "kind"), interface_type, source) {
            result.push(FieldDoc {
                name: item.name.clone(),
                kind: text(field, "kind").to_owned(),
                interface_type: interface_type.to_owned(),
                path: text(field, "path").to_owned(),
                description: description.to_owned(),
            });
        }
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

/// Renders every example Condition in the model's descriptions, keyed by source.
pub fn render(plan: &EmissionPlan, model: &Value) -> BTreeMap<String, Rendered> {
    let root = model::root(model);
    let mut texts: Vec<&str> = Vec::new();
    for extension in list(model, "extensions") {
        if text(extension, "id") == root {
            texts.push(text(extension, "description"));
        }
    }
    for item in model::vocabulary(model, "ownedDeclarations") {
        texts.push(text(item, "description"));
    }
    for item in model::vocabulary(model, "conditionFields") {
        if text(item, "owner") == root {
            texts.push(text(item, "description"));
        }
    }
    let mut dependency_plans: HashMap<String, Option<EmissionPlan>> = HashMap::new();
    let mut rendered = BTreeMap::new();
    let renderer = Renderer::new(plan, model);
    for description in texts {
        for segment in split(description) {
            let Segment::Condition { source, condition } = segment else {
                continue;
            };
            if rendered.contains_key(&source) {
                continue;
            }
            let Some(condition) = condition.as_object() else {
                continue;
            };
            let kind = condition.get("kind").and_then(Value::as_str).unwrap_or("");
            let provider = plan
                .imported
                .iter()
                .find(|item| item.kind == kind)
                .and_then(|imported| {
                    dependency_plans
                        .entry(imported.owner.clone())
                        .or_insert_with(|| dependencies::plan(plan, model, &imported.owner))
                        .clone()
                });
            let provider_renderer = provider
                .as_ref()
                .map(|dependency| Renderer::new(dependency, model));
            let mut imports = Imports::default();
            let Ok(node) = renderer.condition(&mut imports, condition, provider_renderer.as_ref())
            else {
                continue;
            };
            let mut seen = BTreeSet::new();
            if !imports
                .names
                .values()
                .flatten()
                .all(|name| seen.insert(name.clone()))
            {
                // Two crates would give the example the same name; show YAML instead.
                continue;
            }
            rendered.insert(
                source,
                Rendered {
                    imports: imports.lines(),
                    code: node.layout(0, 0, WIDTH),
                },
            );
        }
    }
    rendered
}

/// The known values of open string fields: for each `(type name, field name)`,
/// the values listed in `valueDomains` for a field whose type stays `String`
/// (or a list of `String`). Closed domains are enums and list their members.
pub fn known_values(plan: &EmissionPlan, model: &Value) -> BTreeMap<(String, String), Vec<String>> {
    let renderer = Renderer::new(plan, model);
    let mut result: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for domain in model::vocabulary(model, "valueDomains") {
        let segments: Vec<(&str, bool)> = list(domain, "segments")
            .iter()
            .map(|item| {
                (
                    text(item, "name"),
                    item.get("array").and_then(Value::as_bool).unwrap_or(false),
                )
            })
            .collect();
        let Some(&(first, first_array)) = segments.first() else {
            continue;
        };
        let kind = text(domain, "kind");
        let interface_type = text(domain, "interfaceType");
        let interface = first == "interface";
        let root_name = if interface { interface_type } else { first };
        let Some(root) = renderer.root(kind, interface_type, root_name) else {
            continue;
        };
        let wrapper = !interface
            && root.fields.len() == 1
            && root.fields[0].name == "value"
            && root.fields[0].coordinate == root.coordinate;
        // The steps after the root: a wrapper's one field stands for the first segment.
        let mut steps: Vec<(Option<&str>, bool)> = Vec::new();
        if wrapper {
            steps.push((None, first_array));
        }
        steps.extend(
            segments[1..]
                .iter()
                .map(|(name, array)| (Some(*name), *array)),
        );
        if let Some(found) = walk(plan, root, &steps) {
            let values = list(domain, "values")
                .iter()
                .filter_map(|item| optional(item, "value"))
                .map(str::to_owned);
            let entry = result.entry(found).or_default();
            for value in values {
                if !entry.contains(&value) {
                    entry.push(value);
                }
            }
        }
    }
    result
}

/// Follows `steps` from `start` and returns the last field when its values are strings.
fn walk(
    plan: &EmissionPlan,
    start: &TypePlan,
    steps: &[(Option<&str>, bool)],
) -> Option<(String, String)> {
    let mut current = start;
    for (index, (name, array)) in steps.iter().enumerate() {
        let field = match name {
            None => current.fields.first()?,
            Some(name) => current
                .fields
                .iter()
                .find(|field| field.source_name == *name)?,
        };
        let mut expression = field.expr.clone();
        if *array {
            expression = element(plan, &expression)?;
        }
        if index + 1 == steps.len() {
            return (expression.kind == "string")
                .then(|| (current.name.clone(), field.name.clone()));
        }
        current = plan
            .type_of(&expression)
            .filter(|item| item.kind == Kind::Object)?;
    }
    None
}

/// The item expression of a list, directly or through a list newtype.
fn element(plan: &EmissionPlan, expression: &TypeExpr) -> Option<TypeExpr> {
    if expression.kind == "array" {
        return expression.args.first().cloned();
    }
    let item = plan.type_of(expression)?;
    let inner = item
        .expression
        .as_ref()
        .filter(|inner| inner.kind == "array")?;
    inner.args.first().cloned()
}
