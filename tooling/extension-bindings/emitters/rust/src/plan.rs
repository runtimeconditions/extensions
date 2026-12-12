//! The emission plan: every type, field, member, declaration, and marker of the
//! crate, with its Rust name.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::diagnostics::{Result, fail_at, model_error};
use crate::model::{self, list, location, optional, text};
use crate::naming::{self, Style, Symbol};
use crate::target::PackageTarget;

/// A planned type expression. `kind` is a scalar name, `any`, `object`,
/// `enum`, `alias`, `ref`, `array`, `map`, or `union`; named kinds carry the
/// symbol key of their type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeExpr {
    pub kind: String,
    pub args: Vec<TypeExpr>,
    pub key: String,
}

impl TypeExpr {
    fn plain(kind: &str) -> Self {
        TypeExpr {
            kind: kind.to_owned(),
            args: Vec::new(),
            key: String::new(),
        }
    }

    fn named(kind: &str, key: &str) -> Self {
        TypeExpr {
            kind: kind.to_owned(),
            args: Vec::new(),
            key: key.to_owned(),
        }
    }

    /// Whether the expression names a planned type.
    pub fn is_named(&self) -> bool {
        matches!(self.kind.as_str(), "object" | "enum" | "ref" | "alias")
    }
}

/// A struct field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldPlan {
    pub coordinate: String,
    pub source_name: String,
    pub name: String,
    pub expr: TypeExpr,
    /// The Rust type without `Option` or `Box`.
    pub annotation: String,
    pub required: bool,
    /// Whether the field stores its value in a `Box`, because it closes a cycle.
    pub boxed: bool,
    pub description: String,
}

impl FieldPlan {
    /// The field's Rust type as written.
    pub fn rust_type(&self) -> String {
        let inner = if self.boxed {
            format!("Box<{}>", self.annotation)
        } else {
            self.annotation.clone()
        };
        if self.required {
            inner
        } else {
            format!("Option<{inner}>")
        }
    }
}

/// The crate that provides an imported declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub crate_name: String,
    pub lib_name: String,
}

/// The marker trait a root type implements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerRef {
    pub owner: String,
    pub protocol: String,
    pub method: String,
    pub provider: Option<Provider>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    Alias,
    Enum,
}

/// A member of a string domain enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub value: String,
    pub description: String,
}

/// A named type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypePlan {
    pub key: String,
    pub coordinate: String,
    pub name: String,
    pub kind: Kind,
    pub fields: Vec<FieldPlan>,
    /// For an alias, the array, map, or union expression.
    pub expression: Option<TypeExpr>,
    pub members: Vec<Member>,
    pub marker: Option<MarkerRef>,
    pub is_declaration_field: bool,
    pub schema_coordinate: String,
    pub source_name: String,
    pub description: String,
    /// For a union, whether each variant stores its payload in a `Box`.
    pub boxed_variants: Vec<bool>,
}

impl TypePlan {
    /// Whether the struct derives `Default`: every field is optional.
    pub fn derives_default(&self) -> bool {
        self.kind == Kind::Object && self.fields.iter().all(|field| !field.required)
    }

    /// The alias construct: `array`, `map`, or `union`.
    pub fn alias_kind(&self) -> &str {
        self.expression
            .as_ref()
            .map(|item| item.kind.as_str())
            .unwrap_or("")
    }
}

/// A declaration the root extension owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclarationPlan {
    pub coordinate: String,
    pub kind: String,
    pub function: String,
    pub protocol: String,
    pub method: String,
    pub description: String,
}

/// A declaration of another extension that this crate re-exports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedDeclarationPlan {
    pub coordinate: String,
    pub owner: String,
    pub kind: String,
    pub function: String,
    pub protocol: String,
    pub method: String,
    pub provider: Provider,
}

/// The whole plan.
#[derive(Clone, Debug, PartialEq)]
pub struct EmissionPlan {
    pub target: PackageTarget,
    pub names: BTreeMap<String, String>,
    pub declarations: Vec<DeclarationPlan>,
    pub imported: Vec<ImportedDeclarationPlan>,
    pub types: Vec<TypePlan>,
    pub uses_any: bool,
    pub model_digest: String,
    pub package_description: String,
}

impl EmissionPlan {
    /// The type with a Rust name.
    pub fn type_named(&self, name: &str) -> Option<&TypePlan> {
        self.types.iter().find(|item| item.name == name)
    }

    /// The type a named expression refers to.
    pub fn type_of(&self, expression: &TypeExpr) -> Option<&TypePlan> {
        if !expression.is_named() {
            return None;
        }
        let name = self.names.get(&expression.key)?;
        self.type_named(name)
    }

    /// Whether the crate uses `BTreeMap`: a map newtype or `JsonValue`.
    pub fn uses_btree_map(&self) -> bool {
        self.uses_any
            || self
                .types
                .iter()
                .any(|item| item.kind == Kind::Alias && item.alias_kind() == "map")
    }
}

pub const DECLARATION: &str = "Declaration";
pub const JSON_VALUE: &str = "JsonValue";

/// The Rust type of an expression, without `Option` or `Box`.
pub fn annotate(expression: &TypeExpr, names: &BTreeMap<String, String>) -> String {
    match expression.kind.as_str() {
        "string" => "String".to_owned(),
        "boolean" => "bool".to_owned(),
        "integer" => "i64".to_owned(),
        "number" => "f64".to_owned(),
        "null" => "()".to_owned(),
        "any" => JSON_VALUE.to_owned(),
        "array" => format!("Vec<{}>", annotate(&expression.args[0], names)),
        "map" => format!("BTreeMap<String, {}>", annotate(&expression.args[0], names)),
        _ => names.get(&expression.key).cloned().unwrap_or_default(),
    }
}

/// The marker method: `rc_marker_` and the first 16 hex digits of
/// SHA-256(owner, NUL, declaration coordinate).
pub fn marker_method(owner: &str, coordinate: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(owner.as_bytes());
    digest.update([0u8]);
    digest.update(coordinate.as_bytes());
    let hex: String = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("rc_marker_{}", &hex[..16])
}

/// Replaces a reference to a definition without a type of its own (a scalar,
/// `any`, or another reference) with that definition's expression.
pub fn resolve(
    expression: &TypeExpr,
    definitions: &HashMap<String, TypeExpr>,
    active: &[String],
) -> Result<TypeExpr> {
    if expression.kind == "ref" {
        let key = &expression.key;
        let Some(definition) = definitions.get(key) else {
            return Err(model_error(
                "RCR1012",
                key,
                "reference to a definition that was not planned",
            ));
        };
        if &definition.key == key {
            return Ok(expression.clone());
        }
        if active.contains(key) {
            return Err(model_error(
                "RCR1012",
                key,
                "definition refers to itself without a structure",
            ));
        }
        let mut next = active.to_vec();
        next.push(key.clone());
        return resolve(definition, definitions, &next);
    }
    if expression.args.is_empty() {
        return Ok(expression.clone());
    }
    let args = expression
        .args
        .iter()
        .map(|item| resolve(item, definitions, active))
        .collect::<Result<Vec<_>>>()?;
    Ok(TypeExpr {
        kind: expression.kind.clone(),
        args,
        key: expression.key.clone(),
    })
}

fn json_list(values: &[String]) -> String {
    serde_json::to_string(values).unwrap_or_default()
}

fn direct_dependencies(model: &Value) -> Result<BTreeSet<String>> {
    let root = model::root(model);
    for extension in list(model, "extensions") {
        if text(extension, "id") == root {
            return Ok(list(extension, "dependencies")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect());
        }
    }
    Err(model_error(
        "RCR1011",
        root,
        "root extension is absent from resolved extension closure",
    ))
}

/// The direct dependency crate through which this crate reaches an imported
/// owner: the owner itself when it is a direct dependency, otherwise the first
/// direct dependency, in extension id order, whose closure contains the owner.
fn provider(model: &Value, target: &PackageTarget, owner: &str) -> Result<Provider> {
    let as_provider = |dependency: &crate::target::Dependency| Provider {
        crate_name: dependency.crate_name.clone(),
        lib_name: dependency.lib_name.clone(),
    };
    if let Some(dependency) = target
        .dependencies
        .iter()
        .find(|item| item.extension == owner)
    {
        return Ok(as_provider(dependency));
    }
    let graph: HashMap<&str, Vec<&str>> = list(model, "extensions")
        .iter()
        .map(|item| {
            (
                text(item, "id"),
                list(item, "dependencies")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect(),
            )
        })
        .collect();
    fn reaches<'a>(
        graph: &HashMap<&'a str, Vec<&'a str>>,
        current: &'a str,
        owner: &str,
        visited: &mut HashSet<&'a str>,
    ) -> bool {
        if current == owner {
            return true;
        }
        if !visited.insert(current) {
            return false;
        }
        graph
            .get(current)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .any(|next| reaches(graph, next, owner, visited))
    }
    let mut dependencies: Vec<&crate::target::Dependency> = target.dependencies.iter().collect();
    dependencies.sort_by(|a, b| a.extension.cmp(&b.extension));
    for dependency in dependencies {
        if reaches(&graph, &dependency.extension, owner, &mut HashSet::new()) {
            return Ok(as_provider(dependency));
        }
    }
    Err(model_error(
        "RCR1011",
        owner,
        "imported declaration has no direct dependency provider",
    ))
}

/// The empty object shape of an interface type that no schema of the extension describes.
fn interface_shape(interface: &Value) -> Value {
    json!({
        "kind": "object",
        "provenance": interface.get("provenance").cloned().unwrap_or(Value::Null),
        "properties": [],
    })
}

struct RawField {
    key: String,
    coordinate: String,
    source_name: String,
    expr: TypeExpr,
    required: bool,
    description: String,
}

struct RawType {
    kind: Kind,
    shape: Value,
    expression: Option<TypeExpr>,
    fields: Vec<RawField>,
    members: Vec<(String, String)>,
    marker: Option<MarkerRef>,
}

struct ImportedRaw {
    coordinate: String,
    owner: String,
    kind: String,
    function_key: String,
    protocol_key: String,
    method: String,
    provider: Provider,
}

#[derive(Default)]
struct Builder {
    symbols: Vec<Symbol>,
    raw_types: BTreeMap<String, RawType>,
    type_sources: HashMap<String, String>,
    declaration_field_schemas: HashMap<String, String>,
    any_used: bool,
    definition_keys: HashMap<(String, String), String>,
    referenced: BTreeSet<String>,
    definition_expressions: HashMap<String, TypeExpr>,
}

impl Builder {
    fn register(
        &mut self,
        shape: &Value,
        key: &str,
        source: &str,
        parents: &[String],
        marker: Option<MarkerRef>,
        exact_source: Option<&str>,
    ) -> Result<TypeExpr> {
        let coordinate = location(shape);
        let kind = text(shape, "kind");
        let source_name = exact_source.unwrap_or(source).to_owned();
        match kind {
            "any" => {
                self.any_used = true;
                Ok(TypeExpr::plain("any"))
            }
            "scalar" => {
                let values = list(shape, "values");
                let scalar = text(shape, "scalar");
                if !values.is_empty() && scalar == "string" {
                    if values
                        .iter()
                        .any(|entry| !entry.get("value").is_some_and(Value::is_string))
                    {
                        return Err(model_error(
                            "RCR1012",
                            &coordinate,
                            "string domain contains non-string value",
                        ));
                    }
                    self.symbols.push(
                        Symbol::new(key, &coordinate, source, Style::Pascal).with_parents(parents),
                    );
                    let mut members = Vec::new();
                    for (index, entry) in values.iter().enumerate() {
                        let value = text(entry, "value");
                        let member_key = format!("member:{key}:{index}");
                        self.symbols.push(
                            Symbol::new(
                                &member_key,
                                format!("{coordinate}#value:{value}"),
                                value,
                                Style::Pascal,
                            )
                            .in_namespace(format!("enum:{key}")),
                        );
                        members.push((member_key, value.to_owned()));
                    }
                    self.raw_types.insert(
                        key.to_owned(),
                        RawType {
                            kind: Kind::Enum,
                            shape: shape.clone(),
                            expression: None,
                            fields: Vec::new(),
                            members,
                            marker,
                        },
                    );
                    self.type_sources.insert(key.to_owned(), source_name);
                    return Ok(TypeExpr::named("enum", key));
                }
                Ok(TypeExpr::plain(scalar))
            }
            "ref" => {
                let reference = text(shape, "ref");
                let pointer = reference.strip_prefix('#').unwrap_or(reference);
                let provenance = shape.get("provenance").unwrap_or(&Value::Null);
                let lookup = (
                    text(provenance, "coordinate").to_owned(),
                    pointer.to_owned(),
                );
                let Some(reference_key) = self.definition_keys.get(&lookup).cloned() else {
                    return Err(model_error(
                        "RCR1012",
                        &coordinate,
                        format!("unresolved reference '{reference}'"),
                    ));
                };
                self.referenced.insert(reference_key.clone());
                Ok(TypeExpr::named("ref", &reference_key))
            }
            "object" => {
                self.symbols.push(
                    Symbol::new(key, &coordinate, source, Style::Pascal).with_parents(parents),
                );
                if let Some(marker) = &marker {
                    self.symbols.push(
                        Symbol::new(
                            format!("method:{key}"),
                            &marker.owner,
                            &marker.method,
                            Style::Exact,
                        )
                        .fixed()
                        .in_namespace(format!("fields:{key}")),
                    );
                }
                let required: BTreeSet<&str> = list(shape, "required")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let properties = list(shape, "properties");
                let names: BTreeSet<&str> =
                    properties.iter().map(|item| text(item, "name")).collect();
                let missing: Vec<String> = required
                    .iter()
                    .filter(|name| !names.contains(*name))
                    .map(|name| (*name).to_owned())
                    .collect();
                if !missing.is_empty() {
                    return Err(model_error(
                        "RCR1012",
                        &coordinate,
                        format!("required properties are missing: {}", json_list(&missing)),
                    ));
                }
                if names.len() != properties.len() {
                    return Err(model_error(
                        "RCR1012",
                        &coordinate,
                        "duplicate object property",
                    ));
                }
                let mut child_parents = vec![source.to_owned()];
                child_parents.extend(parents.iter().cloned());
                let mut fields = Vec::new();
                for property in properties {
                    let name = text(property, "name");
                    let property_coordinate = location(property);
                    let field_key = format!("field:{key}:{name}");
                    self.symbols.push(
                        Symbol::new(&field_key, &property_coordinate, name, Style::Snake)
                            .in_namespace(format!("fields:{key}")),
                    );
                    let property_shape = property.get("shape").unwrap_or(&Value::Null);
                    let expr = self.register(
                        property_shape,
                        &format!("type:{key}:{name}"),
                        name,
                        &child_parents,
                        None,
                        None,
                    )?;
                    fields.push(RawField {
                        key: field_key,
                        coordinate: property_coordinate,
                        source_name: name.to_owned(),
                        expr,
                        required: required.contains(name)
                            || property
                                .get("required")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        description: text(property_shape, "description").to_owned(),
                    });
                }
                self.raw_types.insert(
                    key.to_owned(),
                    RawType {
                        kind: Kind::Object,
                        shape: shape.clone(),
                        expression: None,
                        fields,
                        members: Vec::new(),
                        marker,
                    },
                );
                self.type_sources.insert(key.to_owned(), source_name);
                Ok(TypeExpr::named("object", key))
            }
            "array" | "map" | "union" => {
                let children: Vec<&Value> = if kind == "union" {
                    let variants = list(shape, "variants");
                    if variants.is_empty() {
                        return Err(model_error("RCR1012", &coordinate, "union has no variants"));
                    }
                    variants.iter().collect()
                } else {
                    vec![
                        shape
                            .get(if kind == "array" {
                                "items"
                            } else {
                                "mapValues"
                            })
                            .unwrap_or(&Value::Null),
                    ]
                };
                let mut expressions = Vec::new();
                for (index, child) in children.iter().enumerate() {
                    let suffix = match kind {
                        "array" => "Item".to_owned(),
                        "map" => "Value".to_owned(),
                        _ => format!("Variant{}", index + 1),
                    };
                    let base = if kind == "array" {
                        source.strip_suffix(" Value").unwrap_or(source)
                    } else {
                        source
                    };
                    expressions.push(self.register(
                        child,
                        &format!("type:{key}:{suffix}"),
                        &format!("{base} {suffix}"),
                        parents,
                        None,
                        Some(&source_name),
                    )?);
                }
                self.symbols.push(
                    Symbol::new(key, &coordinate, source, Style::Pascal).with_parents(parents),
                );
                self.raw_types.insert(
                    key.to_owned(),
                    RawType {
                        kind: Kind::Alias,
                        shape: shape.clone(),
                        expression: Some(TypeExpr {
                            kind: kind.to_owned(),
                            args: expressions,
                            key: String::new(),
                        }),
                        fields: Vec::new(),
                        members: Vec::new(),
                        marker,
                    },
                );
                self.type_sources.insert(key.to_owned(), source_name);
                Ok(TypeExpr::named("alias", key))
            }
            _ => Err(model_error(
                "RCR1010",
                &coordinate,
                format!("unknown structural node '{kind}'"),
            )),
        }
    }
}

/// Finds the strongly connected components of the named-type graph and returns,
/// for each type key, the component it belongs to.
fn components(edges: &BTreeMap<String, Vec<String>>) -> HashMap<String, usize> {
    struct State<'a> {
        edges: &'a BTreeMap<String, Vec<String>>,
        index: usize,
        indices: HashMap<&'a str, usize>,
        lowlinks: HashMap<&'a str, usize>,
        stack: Vec<&'a str>,
        on_stack: HashSet<&'a str>,
        component: HashMap<String, usize>,
        count: usize,
    }
    fn connect<'a>(state: &mut State<'a>, node: &'a str) {
        state.indices.insert(node, state.index);
        state.lowlinks.insert(node, state.index);
        state.index += 1;
        state.stack.push(node);
        state.on_stack.insert(node);
        let targets: Vec<&'a str> = state
            .edges
            .get(node)
            .map(|items| items.iter().map(String::as_str).collect())
            .unwrap_or_default();
        for next in targets {
            if !state.edges.contains_key(next) {
                continue;
            }
            if !state.indices.contains_key(next) {
                connect(state, next);
                let low = state.lowlinks[node].min(state.lowlinks[next]);
                state.lowlinks.insert(node, low);
            } else if state.on_stack.contains(next) {
                let low = state.lowlinks[node].min(state.indices[next]);
                state.lowlinks.insert(node, low);
            }
        }
        if state.lowlinks[node] == state.indices[node] {
            while let Some(member) = state.stack.pop() {
                state.on_stack.remove(member);
                state.component.insert(member.to_owned(), state.count);
                if member == node {
                    break;
                }
            }
            state.count += 1;
        }
    }
    let mut state = State {
        edges,
        index: 0,
        indices: HashMap::new(),
        lowlinks: HashMap::new(),
        stack: Vec::new(),
        on_stack: HashSet::new(),
        component: HashMap::new(),
        count: 0,
    };
    for node in edges.keys() {
        if !state.indices.contains_key(node.as_str()) {
            connect(&mut state, node);
        }
    }
    state.component
}

/// Builds the emission plan for a model and target.
pub fn build(model: &Value, target: &PackageTarget) -> Result<EmissionPlan> {
    let root = model::root(model).to_owned();
    let package = target.package_key.as_str();
    if root != target.root_extension {
        return Err(fail_at(
            "package-config",
            "RCR1009",
            package,
            format!(
                "target root '{}' differs from model root '{root}'",
                target.root_extension
            ),
            "/rootExtension",
        ));
    }
    let direct: Vec<String> = direct_dependencies(model)?.into_iter().collect();
    let configured: Vec<String> = target
        .dependencies
        .iter()
        .map(|item| item.extension.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if direct != configured {
        return Err(fail_at(
            "package-config",
            "RCR1009",
            package,
            format!(
                "direct dependency set differs: model={}, target={}",
                json_list(&direct),
                json_list(&configured)
            ),
            "/dependencies",
        ));
    }
    let extension_ids: HashSet<&str> = list(model, "extensions")
        .iter()
        .map(|item| text(item, "id"))
        .collect();
    if !configured
        .iter()
        .all(|item| extension_ids.contains(item.as_str()))
    {
        return Err(model_error(
            "RCR1011",
            &root,
            "target dependency is absent from resolved closure",
        ));
    }

    let mut builder = Builder::default();
    let mut declarations: Vec<(String, String, String)> = Vec::new();
    let mut imported: Vec<ImportedRaw> = Vec::new();
    let mut imported_kinds: HashMap<String, usize> = HashMap::new();
    let mut owned_kinds: HashMap<String, String> = HashMap::new();

    for item in model::vocabulary(model, "ownedDeclarations") {
        let coordinate = text(item, "coordinate");
        let kind = text(item, "kind");
        if text(item, "owner") != root {
            return Err(model_error(
                "RCR1011",
                coordinate,
                "owned declaration has a foreign owner",
            ));
        }
        if owned_kinds.contains_key(kind) {
            return Err(model_error(
                "RCR1011",
                coordinate,
                format!("duplicate owned kind '{kind}'"),
            ));
        }
        owned_kinds.insert(kind.to_owned(), coordinate.to_owned());
        builder.symbols.push(
            Symbol::new(
                format!("function:{coordinate}"),
                coordinate,
                kind,
                Style::Snake,
            )
            .fixed(),
        );
        builder.symbols.push(
            Symbol::new(
                format!("protocol:{coordinate}"),
                coordinate,
                format!("{kind} Field"),
                Style::Pascal,
            )
            .fixed(),
        );
        declarations.push((
            coordinate.to_owned(),
            format!("function:{coordinate}"),
            format!("protocol:{coordinate}"),
        ));
    }
    if !declarations.is_empty() {
        builder.symbols.push(
            Symbol::new(
                naming::DECLARATION_KEY,
                "rust:Declaration",
                DECLARATION,
                Style::Pascal,
            )
            .fixed(),
        );
    }
    for item in model::vocabulary(model, "importedDeclarations") {
        let owner = text(item, "owner");
        let coordinate = text(item, "coordinate");
        if owner == root || !extension_ids.contains(owner) {
            return Err(model_error(
                "RCR1011",
                coordinate,
                "invalid imported declaration owner",
            ));
        }
        let kind = text(item, "kind");
        let function_key = format!("import:function:{coordinate}");
        let protocol_key = format!("import:protocol:{coordinate}");
        builder
            .symbols
            .push(Symbol::new(&function_key, coordinate, kind, Style::Snake).fixed());
        builder.symbols.push(
            Symbol::new(
                &protocol_key,
                coordinate,
                format!("{kind} Field"),
                Style::Pascal,
            )
            .fixed(),
        );
        let plan = ImportedRaw {
            coordinate: coordinate.to_owned(),
            owner: owner.to_owned(),
            kind: kind.to_owned(),
            function_key,
            protocol_key,
            method: marker_method(owner, coordinate),
            provider: provider(model, target, owner)?,
        };
        if imported_kinds.contains_key(kind) {
            return Err(model_error(
                "RCR1011",
                coordinate,
                "duplicate imported kind",
            ));
        }
        imported_kinds.insert(kind.to_owned(), imported.len());
        imported.push(plan);
    }

    let marker_for = |kind: &str| -> Option<MarkerRef> {
        if let Some(coordinate) = owned_kinds.get(kind) {
            return Some(MarkerRef {
                owner: root.clone(),
                protocol: format!("protocol:{coordinate}"),
                method: marker_method(&root, coordinate),
                provider: None,
            });
        }
        imported_kinds.get(kind).map(|index| {
            let item = &imported[*index];
            MarkerRef {
                owner: item.owner.clone(),
                protocol: item.protocol_key.clone(),
                method: item.method.clone(),
                provider: Some(item.provider.clone()),
            }
        })
    };

    let mut pending: BTreeMap<String, (Value, Vec<String>)> = BTreeMap::new();
    let mut owned_field_roots: HashSet<(String, String, String)> = HashSet::new();
    for item in model::vocabulary(model, "conditionFields") {
        if text(item, "owner") == root {
            let first = list(item, "segments")
                .first()
                .map(|segment| text(segment, "name"))
                .unwrap_or("");
            owned_field_roots.insert((
                text(item, "kind").to_owned(),
                text(item, "interfaceType").to_owned(),
                first.to_owned(),
            ));
        }
    }
    let mut described_interfaces: HashSet<(String, String)> = HashSet::new();
    let mut scope_projections: HashMap<(String, String), Value> = HashMap::new();
    for item in list(model, "scopes") {
        scope_projections.insert(
            (
                text(item, "kind").to_owned(),
                text(item, "interfaceType").to_owned(),
            ),
            item.get("projection").cloned().unwrap_or(Value::Null),
        );
    }
    for schema in list(model, "schemas") {
        for definition in list(schema, "definitions") {
            let coordinate = text(schema, "coordinate");
            let pointer = text(definition, "jsonPointer");
            builder.definition_keys.insert(
                (coordinate.to_owned(), pointer.to_owned()),
                format!("type:{coordinate}:{pointer}"),
            );
        }
    }

    for schema in list(model, "schemas") {
        if text(schema, "owner") != root {
            continue;
        }
        let schema_coordinate = text(schema, "coordinate");
        let kind = optional(schema, "kind").unwrap_or_else(|| text(schema, "id"));
        let interface_type = optional(schema, "interfaceType").unwrap_or("");
        let mut scope = Vec::new();
        if !interface_type.is_empty() {
            scope.push(interface_type.to_owned());
        }
        if !kind.is_empty() {
            scope.push(kind.to_owned());
        }
        let marker = marker_for(kind);
        let projection = schema.get("projection").unwrap_or(&Value::Null);
        if text(projection, "kind") != "object" {
            return Err(model_error(
                "RCR1012",
                schema_coordinate,
                "root condition projection must be an object",
            ));
        }
        let properties = list(projection, "properties");
        for property in properties {
            let property_name = text(property, "name");
            let is_interface = property_name == "interface" && !interface_type.is_empty();
            if is_interface {
                described_interfaces.insert((kind.to_owned(), interface_type.to_owned()));
            }
            let field_source = if is_interface {
                interface_type
            } else {
                property_name
            };
            let mut field_parents = Vec::new();
            if is_interface {
                field_parents.push(property_name.to_owned());
            }
            field_parents.extend(scope.iter().cloned());
            let key = format!("type:field:{schema_coordinate}:{property_name}");
            builder
                .declaration_field_schemas
                .insert(key.clone(), schema_coordinate.to_owned());
            let mut shape = property.get("shape").cloned().unwrap_or(Value::Null);
            if owned_field_roots.contains(&(
                kind.to_owned(),
                interface_type.to_owned(),
                property_name.to_owned(),
            )) {
                let scope_projection =
                    scope_projections.get(&(kind.to_owned(), interface_type.to_owned()));
                let projected = scope_projection
                    .map(|projection| list(projection, "properties"))
                    .unwrap_or(&[])
                    .iter()
                    .find(|candidate| text(candidate, "name") == property_name);
                let Some(projected) = projected else {
                    return Err(model_error(
                        "RCR1012",
                        schema_coordinate,
                        format!(
                            "condition field '{property_name}' is absent from its scope projection"
                        ),
                    ));
                };
                shape = projected.get("shape").cloned().unwrap_or(Value::Null);
            }
            if text(&shape, "kind") == "object" {
                builder.register(
                    &shape,
                    &key,
                    field_source,
                    &field_parents,
                    marker.clone(),
                    None,
                )?;
                continue;
            }
            let Some(marker) = marker.clone() else {
                return Err(model_error(
                    "RCR1011",
                    schema_coordinate,
                    format!("field '{property_name}' has no declaration contract"),
                ));
            };
            let coordinate = location(property);
            builder.symbols.push(
                Symbol::new(&key, &coordinate, field_source, Style::Pascal)
                    .with_parents(&field_parents),
            );
            builder.symbols.push(
                Symbol::new(
                    format!("method:{key}"),
                    &marker.owner,
                    &marker.method,
                    Style::Exact,
                )
                .fixed()
                .in_namespace(format!("fields:{key}")),
            );
            let value_key = format!("field:{key}:value");
            builder.symbols.push(
                Symbol::new(&value_key, &coordinate, "value", Style::Snake)
                    .fixed()
                    .in_namespace(format!("fields:{key}")),
            );
            let expr = builder.register(
                &shape,
                &format!("type:{key}:value"),
                &format!("{field_source} Value"),
                &field_parents,
                None,
                None,
            )?;
            builder.raw_types.insert(
                key.clone(),
                RawType {
                    kind: Kind::Object,
                    shape: shape.clone(),
                    expression: None,
                    fields: vec![RawField {
                        key: value_key,
                        coordinate,
                        source_name: "value".to_owned(),
                        expr,
                        required: true,
                        description: text(&shape, "description").to_owned(),
                    }],
                    members: Vec::new(),
                    marker: Some(marker),
                },
            );
            builder.type_sources.insert(key, field_source.to_owned());
        }
        for definition in list(schema, "definitions") {
            let definition_key = builder.definition_keys[&(
                schema_coordinate.to_owned(),
                text(definition, "jsonPointer").to_owned(),
            )]
                .clone();
            pending.insert(definition_key.clone(), (definition.clone(), scope.clone()));
            if properties.is_empty() {
                builder.referenced.insert(definition_key);
            }
        }
    }

    // An interface type the extension declares but no schema of its own describes
    // still needs a type, or a declaration of its kind could never name it.
    for item in model::vocabulary(model, "interfaces") {
        let kind = text(item, "kind");
        let interface_type = text(item, "type");
        if text(item, "owner") != root
            || described_interfaces.contains(&(kind.to_owned(), interface_type.to_owned()))
        {
            continue;
        }
        let coordinate = text(item, "coordinate");
        let Some(marker) = marker_for(kind) else {
            return Err(model_error(
                "RCR1011",
                coordinate,
                format!("kind '{kind}' has no declaration contract"),
            ));
        };
        let parents = vec![
            "interface".to_owned(),
            interface_type.to_owned(),
            kind.to_owned(),
        ];
        builder.register(
            &interface_shape(item),
            &format!("type:interface:{coordinate}"),
            interface_type,
            &parents,
            Some(marker),
            None,
        )?;
    }

    // Planning a definition can reference more definitions; each pass removes
    // what it plans, so the loop ends.
    loop {
        let required: Vec<String> = builder
            .referenced
            .iter()
            .filter(|item| pending.contains_key(*item))
            .cloned()
            .collect();
        if required.is_empty() {
            break;
        }
        for definition_key in required {
            let (definition, scope) = pending.remove(&definition_key).unwrap_or_default();
            let shape = definition.get("shape").cloned().unwrap_or(Value::Null);
            let expression = builder.register(
                &shape,
                &definition_key,
                text(&definition, "name"),
                &scope,
                None,
                None,
            )?;
            builder
                .definition_expressions
                .insert(definition_key, expression);
        }
    }

    let names = naming::allocate_symbols(package, &builder.symbols)?;

    // Resolve every expression first, so the cycle graph sees the final types.
    let mut resolved_fields: BTreeMap<String, Vec<TypeExpr>> = BTreeMap::new();
    let mut resolved_expressions: BTreeMap<String, Option<TypeExpr>> = BTreeMap::new();
    for (key, raw) in &builder.raw_types {
        let fields = raw
            .fields
            .iter()
            .map(|field| resolve(&field.expr, &builder.definition_expressions, &[]))
            .collect::<Result<Vec<_>>>()?;
        resolved_fields.insert(key.clone(), fields);
        let expression = match &raw.expression {
            Some(expression) => Some(resolve(expression, &builder.definition_expressions, &[])?),
            None => None,
        };
        resolved_expressions.insert(key.clone(), expression);
    }
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, raw) in &builder.raw_types {
        let mut targets = Vec::new();
        match raw.kind {
            Kind::Object => {
                for expr in &resolved_fields[key] {
                    if expr.is_named() {
                        targets.push(expr.key.clone());
                    }
                }
            }
            Kind::Alias => {
                if let Some(expression) = &resolved_expressions[key]
                    && expression.kind == "union"
                {
                    for arg in &expression.args {
                        if arg.is_named() {
                            targets.push(arg.key.clone());
                        }
                    }
                }
            }
            Kind::Enum => {}
        }
        edges.insert(key.clone(), targets);
    }
    let component = components(&edges);
    let boxed = |from: &str, to: &TypeExpr| -> bool {
        to.is_named()
            && component
                .get(from)
                .is_some_and(|value| component.get(&to.key) == Some(value))
    };

    let mut types = Vec::new();
    for (key, raw) in &builder.raw_types {
        let mut fields = Vec::new();
        for (field, expr) in raw.fields.iter().zip(&resolved_fields[key]) {
            fields.push(FieldPlan {
                coordinate: field.coordinate.clone(),
                source_name: field.source_name.clone(),
                name: names[&field.key].clone(),
                annotation: annotate(expr, &names),
                boxed: boxed(key, expr),
                expr: expr.clone(),
                required: field.required,
                description: field.description.clone(),
            });
        }
        fields.sort_by(|a, b| {
            (!a.required, a.name.as_str(), a.coordinate.as_str()).cmp(&(
                !b.required,
                b.name.as_str(),
                b.coordinate.as_str(),
            ))
        });
        let member_values = list(&raw.shape, "values");
        let members = raw
            .members
            .iter()
            .enumerate()
            .map(|(index, (member_key, value))| Member {
                name: names[member_key].clone(),
                value: value.clone(),
                description: member_values
                    .get(index)
                    .map(|entry| text(entry, "description"))
                    .unwrap_or("")
                    .to_owned(),
            })
            .collect();
        let marker = raw.marker.as_ref().map(|marker| MarkerRef {
            owner: marker.owner.clone(),
            protocol: names[&marker.protocol].clone(),
            method: marker.method.clone(),
            provider: marker.provider.clone(),
        });
        let expression = resolved_expressions[key].clone();
        let boxed_variants = match &expression {
            Some(expression) if expression.kind == "union" => {
                expression.args.iter().map(|arg| boxed(key, arg)).collect()
            }
            _ => Vec::new(),
        };
        types.push(TypePlan {
            key: key.clone(),
            coordinate: location(&raw.shape),
            name: names[key].clone(),
            kind: raw.kind,
            fields,
            expression,
            members,
            marker,
            is_declaration_field: raw.marker.is_some() && raw.kind == Kind::Object,
            schema_coordinate: builder
                .declaration_field_schemas
                .get(key)
                .cloned()
                .unwrap_or_default(),
            source_name: builder.type_sources[key].clone(),
            description: text(&raw.shape, "description").to_owned(),
            boxed_variants,
        });
    }
    declarations.sort_by(|a, b| a.0.cmp(&b.0));
    let owned = model::vocabulary(model, "ownedDeclarations");
    let result_declarations = declarations
        .iter()
        .map(|(coordinate, function_key, protocol_key)| {
            let item = owned
                .iter()
                .find(|item| text(item, "coordinate") == coordinate);
            DeclarationPlan {
                coordinate: coordinate.clone(),
                kind: item.map(|item| text(item, "kind")).unwrap_or("").to_owned(),
                function: names[function_key].clone(),
                protocol: names[protocol_key].clone(),
                method: marker_method(&root, coordinate),
                description: item
                    .map(|item| text(item, "description"))
                    .unwrap_or("")
                    .to_owned(),
            }
        })
        .collect();
    imported.sort_by(|a, b| a.coordinate.cmp(&b.coordinate));
    let result_imported = imported
        .iter()
        .map(|item| ImportedDeclarationPlan {
            coordinate: item.coordinate.clone(),
            owner: item.owner.clone(),
            kind: item.kind.clone(),
            function: names[&item.function_key].clone(),
            protocol: names[&item.protocol_key].clone(),
            method: item.method.clone(),
            provider: item.provider.clone(),
        })
        .collect();
    Ok(EmissionPlan {
        target: target.clone(),
        names,
        declarations: result_declarations,
        imported: result_imported,
        types,
        uses_any: builder.any_used,
        model_digest: model::digest(model).to_owned(),
        package_description: model::root_description(model).to_owned(),
    })
}
