//! `verify`: checks a generated crate against the plan without compiling it.
//! The order is the file inventory, `Cargo.toml`, the binding manifest, then
//! the API lines read from the source with `syn`, one line per public item.

use std::collections::BTreeSet;
use std::path::Path;

use proc_macro2::{Delimiter, Group, Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use serde_json::Value;
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Fields, FnArg, ImplItem, Item, ReturnType, Signature, TraitItem, UseTree, Visibility,
};

use crate::diagnostics::{Result, message};
use crate::metadata::{self, MANIFEST_PATH};
use crate::plan::{DECLARATION, EmissionPlan, JSON_VALUE, Kind, annotate};
use crate::source::{ALLOWED_LINTS, reexports};
use crate::templates;

const REQUIRED: &[&str] = &["Cargo.toml", "src/lib.rs", "src/bindings.rs", MANIFEST_PATH];

fn files_under(root: &Path, directory: &Path, output: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            files_under(root, &path, output)?;
        } else {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            output.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// The API lines the plan expects, sorted.
pub fn expected_api(plan: &EmissionPlan) -> Vec<String> {
    let mut lines = vec!["use|bindings|*".to_owned()];
    for (library, name) in reexports(plan) {
        lines.push(format!("use|{library}|{name}"));
    }
    if !plan.declarations.is_empty() {
        lines.push(format!(
            "struct|{DECLARATION}|tuple|Clone,Copy,Debug,Eq,PartialEq"
        ));
        lines.push(format!("private-field|{DECLARATION}|0|()"));
    }
    for declaration in &plan.declarations {
        lines.push(format!("trait|{}", declaration.protocol));
        lines.push(format!(
            "trait-fn|{}|{}|fn(&self)",
            declaration.protocol, declaration.method
        ));
        lines.push(format!(
            "fn|{}|fn(fields: &[&dyn {}]) -> {DECLARATION}",
            declaration.function, declaration.protocol
        ));
    }
    if plan.uses_any {
        lines.push(format!("enum|{JSON_VALUE}|Clone,Debug,PartialEq"));
        for (variant, payload) in [
            ("Null", String::new()),
            ("Bool", "bool".to_owned()),
            ("Integer", "i64".to_owned()),
            ("Number", "f64".to_owned()),
            ("String", "String".to_owned()),
            ("Array", format!("Vec<{JSON_VALUE}>")),
            ("Object", format!("BTreeMap<String, {JSON_VALUE}>")),
        ] {
            lines.push(format!("variant|{JSON_VALUE}|{variant}|{payload}"));
        }
    }
    for item in &plan.types {
        let name = &item.name;
        match item.kind {
            Kind::Object => {
                let derives = if item.derives_default() {
                    "Clone,Debug,Default,PartialEq"
                } else {
                    "Clone,Debug,PartialEq"
                };
                lines.push(format!("struct|{name}|named|{derives}"));
                for field in &item.fields {
                    lines.push(format!("field|{name}|{}|{}", field.name, field.rust_type()));
                }
                if let Some(marker) = &item.marker {
                    lines.push(format!("impl|{name}|{}", marker.protocol));
                    lines.push(format!(
                        "impl-fn|{name}|{}|{}|fn(&self)",
                        marker.protocol, marker.method
                    ));
                }
            }
            Kind::Enum => {
                lines.push(format!("enum|{name}|Clone,Copy,Debug,Eq,Hash,PartialEq"));
                for member in &item.members {
                    lines.push(format!("variant|{name}|{}|", member.name));
                }
                lines.push(format!(
                    "method|{name}|value|const fn(self) -> &'static str"
                ));
            }
            Kind::Alias => {
                let Some(expression) = &item.expression else {
                    continue;
                };
                if expression.kind == "union" {
                    lines.push(format!("enum|{name}|Clone,Debug,PartialEq"));
                    for (index, argument) in expression.args.iter().enumerate() {
                        let annotation = annotate(argument, &plan.names);
                        let boxed = item.boxed_variants.get(index).copied().unwrap_or(false);
                        let payload = if boxed {
                            format!("Box<{annotation}>")
                        } else {
                            annotation
                        };
                        lines.push(format!("variant|{name}|Variant{}|{payload}", index + 1));
                    }
                } else {
                    lines.push(format!("struct|{name}|tuple|Clone,Debug,PartialEq"));
                    lines.push(format!(
                        "field|{name}|0|{}",
                        annotate(expression, &plan.names)
                    ));
                }
            }
        }
    }
    lines.sort();
    lines
}

fn read(input: &Path, path: &str) -> Result<String> {
    std::fs::read_to_string(input.join(path))
        .map_err(|_| message(format!("{path} is missing from the package")))
}

/// Verifies a generated crate and returns its API lines.
pub fn verify(plan: &EmissionPlan, input: &Path, model: &Value) -> Result<Vec<String>> {
    for path in REQUIRED {
        if !input.join(path).is_file() {
            return Err(message(format!("{path} is missing from the package")));
        }
    }
    let mut sources = Vec::new();
    files_under(input, &input.join("src"), &mut sources)
        .map_err(|_| message("src is missing from the package"))?;
    sources.sort();
    for path in sources {
        if !SOURCES.contains(&path.as_str()) {
            return Err(message(format!("unexpected file {path}")));
        }
    }
    if read(input, "Cargo.toml")? != templates::cargo_toml(plan, model)? {
        return Err(message(
            "Cargo.toml differs from the package target and normalized model",
        ));
    }
    if read(input, MANIFEST_PATH)? != metadata::render_manifest(plan, model)? {
        return Err(message(
            "binding manifest mappings differ from normalized model",
        ));
    }
    let actual = api_surface(input)?;
    let expected = expected_api(plan);
    let actual_set: BTreeSet<&String> = actual.iter().collect();
    let expected_set: BTreeSet<&String> = expected.iter().collect();
    if let Some(missing) = expected_set.difference(&actual_set).next() {
        return Err(message(format!(
            "native API or conformance mismatch: missing {missing}"
        )));
    }
    if let Some(unexpected) = actual_set.difference(&expected_set).next() {
        return Err(message(format!(
            "native API or conformance mismatch: unexpected {unexpected}"
        )));
    }
    Ok(actual)
}

/// The source files whose items make up the API.
pub const SOURCES: &[&str] = &["src/lib.rs", "src/bindings.rs"];

enum Piece {
    Word(String),
    Punct(char, Spacing),
}

fn pieces(tokens: TokenStream, output: &mut Vec<Piece>) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ('(', ')'),
                    Delimiter::Bracket => ('[', ']'),
                    Delimiter::Brace => ('{', '}'),
                    Delimiter::None => {
                        pieces(group.stream(), output);
                        continue;
                    }
                };
                output.push(Piece::Punct(open, Spacing::Alone));
                pieces(group.stream(), output);
                output.push(Piece::Punct(close, Spacing::Alone));
            }
            TokenTree::Ident(ident) => {
                if let Some(Piece::Punct('\'', Spacing::Joint)) = output.last() {
                    output.pop();
                    output.push(Piece::Word(format!("'{ident}")));
                } else {
                    output.push(Piece::Word(ident.to_string()));
                }
            }
            TokenTree::Punct(punct) => output.push(Piece::Punct(punct.as_char(), punct.spacing())),
            TokenTree::Literal(literal) => output.push(Piece::Word(literal.to_string())),
        }
    }
}

/// Tokens in the API normal form: no spaces, except one between two words,
/// one after `,` and after a `:` that is not part of `::`, and one on each side
/// of `->`.
pub fn normal(tokens: TokenStream) -> String {
    let mut list = Vec::new();
    pieces(tokens, &mut list);
    let mut text = String::new();
    let mut index = 0;
    while index < list.len() {
        match &list[index] {
            Piece::Word(word) => {
                if index > 0 && matches!(list[index - 1], Piece::Word(_)) {
                    text.push(' ');
                }
                text.push_str(word);
            }
            Piece::Punct(':', Spacing::Joint)
                if matches!(list.get(index + 1), Some(Piece::Punct(':', _))) =>
            {
                text.push_str("::");
                index += 1;
            }
            Piece::Punct('-', Spacing::Joint)
                if matches!(list.get(index + 1), Some(Piece::Punct('>', _))) =>
            {
                text.push_str(" -> ");
                index += 1;
            }
            Piece::Punct(character @ (',' | ':'), _) => {
                text.push(*character);
                text.push(' ');
            }
            Piece::Punct(character, _) => text.push(*character),
        }
        index += 1;
    }
    text.trim_end().to_owned()
}

fn tokens<T: ToTokens>(value: &T) -> String {
    normal(value.to_token_stream())
}

/// A signature as `[const ]fn(<inputs>)[ -> <output>]`.
pub fn signature(signature: &Signature) -> String {
    let inputs: Vec<String> = signature
        .inputs
        .iter()
        .map(|input| match input {
            FnArg::Receiver(receiver) => tokens(receiver),
            FnArg::Typed(typed) => format!("{}: {}", tokens(&typed.pat), tokens(&typed.ty)),
        })
        .collect();
    let constness = if signature.constness.is_some() {
        "const "
    } else {
        ""
    };
    let generics = if signature.generics.params.is_empty() {
        String::new()
    } else {
        tokens(&signature.generics)
    };
    let output = match &signature.output {
        ReturnType::Default => String::new(),
        ReturnType::Type(_, ty) => format!(" -> {}", tokens(ty)),
    };
    format!("{constness}fn{generics}({}){output}", inputs.join(", "))
}

fn derives(attributes: &[Attribute]) -> String {
    let mut names = Vec::new();
    for attribute in attributes {
        if attribute.path().is_ident("derive")
            && let Ok(paths) =
                attribute.parse_args_with(Punctuated::<syn::Path, syn::Token![,]>::parse_terminated)
        {
            names.extend(paths.iter().map(tokens));
        }
    }
    names.sort();
    names.join(",")
}

fn attributes(item: &str, attributes: &[Attribute], lines: &mut Vec<String>) {
    for attribute in attributes {
        if attribute.path().is_ident("doc") || attribute.path().is_ident("derive") {
            continue;
        }
        let text = tokens(&attribute.meta);
        if ALLOWED_LINTS
            .iter()
            .any(|(lint, _)| text == format!("allow({lint})"))
        {
            continue;
        }
        lines.push(format!("attr|{item}|{text}"));
    }
}

fn public(visibility: &Visibility) -> bool {
    matches!(visibility, Visibility::Public(_))
}

fn uses(tree: &UseTree, prefix: &[String], lines: &mut Vec<String>) {
    match tree {
        UseTree::Path(path) => {
            let mut next = prefix.to_vec();
            next.push(path.ident.to_string());
            uses(&path.tree, &next, lines);
        }
        UseTree::Name(name) => lines.push(format!("use|{}|{}", prefix.join("::"), name.ident)),
        UseTree::Rename(rename) => lines.push(format!(
            "use|{}|{} as {}",
            prefix.join("::"),
            rename.ident,
            rename.rename
        )),
        UseTree::Glob(_) => lines.push(format!("use|{}|*", prefix.join("::"))),
        UseTree::Group(group) => {
            for item in &group.items {
                uses(item, prefix, lines);
            }
        }
    }
}

fn item_lines(item: &Item, lines: &mut Vec<String>) {
    match item {
        Item::Use(item) if public(&item.vis) => {
            let mut prefix = Vec::new();
            if item.leading_colon.is_some() {
                prefix.push(String::new());
            }
            uses(&item.tree, &prefix, lines);
        }
        Item::Struct(item) if public(&item.vis) => {
            let name = item.ident.to_string();
            let shape = match &item.fields {
                Fields::Named(_) => "named",
                Fields::Unnamed(_) => "tuple",
                Fields::Unit => "unit",
            };
            lines.push(format!("struct|{name}|{shape}|{}", derives(&item.attrs)));
            attributes(&name, &item.attrs, lines);
            for (index, field) in item.fields.iter().enumerate() {
                let field_name = field
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| index.to_string());
                // A private field is not API, but it stops other crates from
                // writing a struct literal, so it is recorded too.
                let line = if public(&field.vis) {
                    "field"
                } else {
                    "private-field"
                };
                lines.push(format!("{line}|{name}|{field_name}|{}", tokens(&field.ty)));
            }
        }
        Item::Enum(item) if public(&item.vis) => {
            let name = item.ident.to_string();
            lines.push(format!("enum|{name}|{}", derives(&item.attrs)));
            attributes(&name, &item.attrs, lines);
            for variant in &item.variants {
                let payload = match &variant.fields {
                    Fields::Unit => String::new(),
                    Fields::Unnamed(fields) => fields
                        .unnamed
                        .iter()
                        .map(|field| tokens(&field.ty))
                        .collect::<Vec<_>>()
                        .join(", "),
                    Fields::Named(fields) => tokens(fields),
                };
                lines.push(format!("variant|{name}|{}|{payload}", variant.ident));
            }
        }
        Item::Trait(item) if public(&item.vis) => {
            let name = item.ident.to_string();
            lines.push(format!("trait|{name}"));
            attributes(&name, &item.attrs, lines);
            for member in &item.items {
                match member {
                    TraitItem::Fn(function) => {
                        lines.push(format!(
                            "trait-fn|{name}|{}|{}",
                            function.sig.ident,
                            signature(&function.sig)
                        ));
                    }
                    other => lines.push(format!("trait-item|{name}|{}", tokens(other))),
                }
            }
        }
        Item::Impl(item) => {
            let self_type = tokens(&item.self_ty);
            match &item.trait_ {
                Some((_, path, _)) => {
                    let trait_name = tokens(path);
                    lines.push(format!("impl|{self_type}|{trait_name}"));
                    attributes(&self_type, &item.attrs, lines);
                    for member in &item.items {
                        if let ImplItem::Fn(function) = member {
                            lines.push(format!(
                                "impl-fn|{self_type}|{trait_name}|{}|{}",
                                function.sig.ident,
                                signature(&function.sig)
                            ));
                        }
                    }
                }
                None => {
                    for member in &item.items {
                        if let ImplItem::Fn(function) = member
                            && public(&function.vis)
                        {
                            lines.push(format!(
                                "method|{self_type}|{}|{}",
                                function.sig.ident,
                                signature(&function.sig)
                            ));
                        }
                    }
                }
            }
        }
        Item::Fn(item) if public(&item.vis) => {
            let name = item.sig.ident.to_string();
            lines.push(format!("fn|{name}|{}", signature(&item.sig)));
            attributes(&name, &item.attrs, lines);
        }
        Item::Use(_) | Item::Struct(_) | Item::Enum(_) | Item::Trait(_) | Item::Fn(_) => {}
        other => {
            let exported = match other {
                Item::Const(item) => public(&item.vis),
                Item::Static(item) => public(&item.vis),
                Item::Type(item) => public(&item.vis),
                Item::Union(item) => public(&item.vis),
                Item::Mod(item) => public(&item.vis),
                Item::ExternCrate(item) => public(&item.vis),
                Item::TraitAlias(item) => public(&item.vis),
                Item::Macro(item) => item
                    .attrs
                    .iter()
                    .any(|attribute| attribute.path().is_ident("macro_export")),
                // Foreign blocks and anything syn does not model are never
                // generated, so they always count.
                _ => true,
            };
            if exported {
                lines.push(format!(
                    "other|{}",
                    normal(without_docs(other.to_token_stream()))
                ));
            }
        }
    }
}

/// Tokens without `#[doc = ...]` and `#![doc = ...]` attributes, at any depth.
fn without_docs(stream: TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut output = Vec::new();
    let mut index = 0;
    while index < trees.len() {
        if let TokenTree::Punct(punct) = &trees[index]
            && punct.as_char() == '#'
        {
            let mut next = index + 1;
            if matches!(trees.get(next), Some(TokenTree::Punct(bang)) if bang.as_char() == '!') {
                next += 1;
            }
            if let Some(TokenTree::Group(group)) = trees.get(next)
                && group.delimiter() == Delimiter::Bracket
                && matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(ident)) if ident == "doc")
            {
                index = next + 1;
                continue;
            }
        }
        match &trees[index] {
            TokenTree::Group(group) => output.push(TokenTree::Group(Group::new(
                group.delimiter(),
                without_docs(group.stream()),
            ))),
            tree => output.push(tree.clone()),
        }
        index += 1;
    }
    output.into_iter().collect()
}

/// The API lines of source text.
pub fn source_lines(path: &str, text: &str) -> Result<Vec<String>> {
    let file = syn::parse_file(text).map_err(|error| {
        message(format!(
            "native API or conformance mismatch: cannot parse {path}: {error}"
        ))
    })?;
    let mut lines = Vec::new();
    let module = path.trim_start_matches("src/").trim_end_matches(".rs");
    attributes(module, &file.attrs, &mut lines);
    for item in &file.items {
        item_lines(item, &mut lines);
    }
    Ok(lines)
}

/// The sorted API lines of a generated crate directory.
pub fn api_surface(input: &Path) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for path in SOURCES {
        let text = std::fs::read_to_string(input.join(path))
            .map_err(|_| message(format!("{path} is missing from the package")))?;
        lines.extend(source_lines(path, &text)?);
    }
    lines.sort();
    Ok(lines)
}
