//! The crate's Rust sources and README, rustdoc-safe documentation, and writing
//! the files. Text is written directly in the layout `rustfmt` produces with
//! style edition 2024, so no formatter runs.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde_json::Value;

use crate::diagnostics::{Result, fail};
use crate::examples::{self, Rendered, Segment, dedent};
use crate::metadata::{self, header};
use crate::plan::{DECLARATION, EmissionPlan, Kind, TypePlan, annotate};
use crate::reference;
use crate::templates;

pub const MAX_WIDTH: usize = 100;

/// The lint allow list at the top of `src/bindings.rs`: things the model decides.
pub const ALLOWED_LINTS: &[(&str, &str)] = &[
    (
        "clippy::enum_variant_names",
        "Variant<n> names and domain values",
    ),
    (
        "clippy::large_enum_variant",
        "union payload sizes come from the model",
    ),
    (
        "clippy::doc_lazy_continuation",
        "descriptions are extension text",
    ),
];

/// Renders extension documentation as doc comment lines (`///` or `//!`).
/// Example Conditions become Rust examples, or YAML when they cannot.
pub fn doc_comment(
    text: &str,
    indent: &str,
    marker: &str,
    examples: &BTreeMap<String, Rendered>,
) -> Vec<String> {
    let width = MAX_WIDTH.saturating_sub(indent.len() + marker.len() + 1);
    let mut body: Vec<String> = Vec::new();
    for segment in examples::split(text.trim()) {
        let lines = match segment {
            Segment::Prose(prose) => prose_lines(&prose, width),
            Segment::Condition { source, .. } => match examples.get(&source) {
                Some(rendered) => {
                    let mut lines = vec!["```rust".to_owned()];
                    lines.extend(rendered.lines());
                    lines.push("```".to_owned());
                    lines
                }
                None => {
                    let mut lines = vec!["```yaml".to_owned()];
                    lines.extend(
                        dedent(&source)
                            .trim()
                            .split('\n')
                            .map(|line| line.trim_end().replace('\t', "    ")),
                    );
                    lines.push("```".to_owned());
                    lines
                }
            },
        };
        if lines.is_empty() {
            continue;
        }
        if !body.is_empty() {
            body.push(String::new());
        }
        body.extend(lines);
    }
    body.into_iter()
        .map(|line| {
            if line.is_empty() {
                format!("{indent}{marker}")
            } else {
                format!("{indent}{marker} {line}")
            }
        })
        .collect()
}

fn derives(item: &TypePlan) -> &'static str {
    match item.kind {
        Kind::Enum => "#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]",
        Kind::Object if item.derives_default() => "#[derive(Clone, Debug, Default, PartialEq)]",
        _ => "#[derive(Clone, Debug, PartialEq)]",
    }
}

/// A tuple payload `head(ty)tail` as rustfmt writes it: on one line when it
/// fits, otherwise with the type on its own line.
fn tuple(indent: &str, head: &str, ty: &str, tail: &str) -> Vec<String> {
    let line = format!("{indent}{head}({ty}){tail}");
    if line.chars().count() <= MAX_WIDTH {
        return vec![line];
    }
    vec![
        format!("{indent}{head}("),
        format!("{indent}    {ty},"),
        format!("{indent}){tail}"),
    ]
}

struct Writer<'a> {
    plan: &'a EmissionPlan,
    examples: &'a BTreeMap<String, Rendered>,
    known: BTreeMap<(String, String), Vec<String>>,
    lines: Vec<String>,
}

/// The sentence that lists the known values of an open string field.
fn known_sentence(values: &[String]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|value| {
            if value.contains('`') || value.is_empty() {
                rust_string(value)
            } else {
                format!("`{value}`")
            }
        })
        .collect();
    format!(
        "Known values: {}. Other values are allowed.",
        items.join(", ")
    )
}

impl Writer<'_> {
    fn push(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    fn blank(&mut self) {
        self.lines.push(String::new());
    }

    fn doc(&mut self, text: &str, indent: &str) {
        let lines = doc_comment(text, indent, "///", self.examples);
        self.lines.extend(lines);
    }

    fn declarations(&mut self) {
        if self.plan.declarations.is_empty() {
            return;
        }
        self.blank();
        self.push("/// The value a declaration function returns. It holds no data.");
        self.push("#[derive(Clone, Copy, Debug, Eq, PartialEq)]");
        self.push(format!("pub struct {DECLARATION}(());"));
        let mut declarations: Vec<_> = self.plan.declarations.iter().collect();
        declarations.sort_by(|a, b| a.function.cmp(&b.function));
        for declaration in declarations {
            self.blank();
            self.push(format!(
                "/// Marks the types that `{}` accepts in a Condition of kind `{}`.",
                declaration.function, declaration.kind
            ));
            self.push(format!("pub trait {} {{", declaration.protocol));
            self.push("    #[doc(hidden)]");
            self.push(format!("    fn {}(&self);", declaration.method));
            self.push("}");
            self.blank();
            let text = if declaration.description.trim().is_empty() {
                format!("Declares a Condition of kind `{}`.", declaration.kind)
            } else {
                format!(
                    "Declares a Condition of kind `{}`.\n\n{}",
                    declaration.kind, declaration.description
                )
            };
            self.doc(&text, "");
            let signature = format!(
                "pub fn {}(fields: &[&dyn {}]) -> {DECLARATION} {{",
                declaration.function, declaration.protocol
            );
            if signature.chars().count() <= MAX_WIDTH {
                self.push(signature);
            } else {
                self.push(format!("pub fn {}(", declaration.function));
                self.push(format!("    fields: &[&dyn {}],", declaration.protocol));
                self.push(format!(") -> {DECLARATION} {{"));
            }
            self.push("    let _ = fields;");
            self.push(format!("    {DECLARATION}(())"));
            self.push("}");
        }
    }

    fn object(&mut self, item: &TypePlan) {
        self.push(derives(item));
        if item.fields.is_empty() {
            self.push(format!("pub struct {} {{}}", item.name));
            return;
        }
        self.push(format!("pub struct {} {{", item.name));
        for field in &item.fields {
            let key = (item.name.clone(), field.name.clone());
            match self.known.get(&key) {
                Some(values) if field.description.trim().is_empty() => {
                    self.doc(&known_sentence(values), "    ");
                }
                Some(values) => {
                    let text = format!("{}\n\n{}", field.description, known_sentence(values));
                    self.doc(&text, "    ");
                }
                None => self.doc(&field.description, "    "),
            }
            self.push(format!("    pub {}: {},", field.name, field.rust_type()));
        }
        self.push("}");
    }

    fn alias(&mut self, item: &TypePlan) {
        let Some(expression) = &item.expression else {
            return;
        };
        self.push(derives(item));
        if expression.kind == "union" {
            self.push(format!("pub enum {} {{", item.name));
            for (index, argument) in expression.args.iter().enumerate() {
                let annotation = annotate(argument, &self.plan.names);
                let boxed = item.boxed_variants.get(index).copied().unwrap_or(false);
                let ty = if boxed {
                    format!("Box<{annotation}>")
                } else {
                    annotation
                };
                let lines = tuple("    ", &format!("Variant{}", index + 1), &ty, ",");
                self.lines.extend(lines);
            }
            self.push("}");
        } else {
            let lines = tuple(
                "",
                &format!("pub struct {}", item.name),
                &format!("pub {}", annotate(expression, &self.plan.names)),
                ";",
            );
            self.lines.extend(lines);
        }
    }

    fn domain(&mut self, item: &TypePlan) {
        self.push(derives(item));
        self.push(format!("pub enum {} {{", item.name));
        for member in &item.members {
            self.doc(&member.description, "    ");
            self.push(format!("    {},", member.name));
        }
        self.push("}");
        self.blank();
        self.push(format!("impl {} {{", item.name));
        self.push("    /// The value this member stands for.");
        self.push("    pub const fn value(self) -> &'static str {");
        self.push("        match self {");
        for member in &item.members {
            let arm = format!(
                "            Self::{} => {},",
                member.name,
                rust_string(&member.value)
            );
            if arm.chars().count() <= MAX_WIDTH {
                self.push(arm);
            } else {
                self.push(format!("            Self::{} => {{", member.name));
                self.push(format!("                {}", rust_string(&member.value)));
                self.push("            }");
            }
        }
        self.push("        }");
        self.push("    }");
        self.push("}");
    }

    fn named_type(&mut self, item: &TypePlan) {
        self.blank();
        self.doc(&item.description, "");
        match item.kind {
            Kind::Object => self.object(item),
            Kind::Alias => self.alias(item),
            Kind::Enum => self.domain(item),
        }
        if let Some(marker) = &item.marker
            && item.kind == Kind::Object
        {
            self.blank();
            self.push(format!("impl {} for {} {{", marker.protocol, item.name));
            self.push(format!("    fn {}(&self) {{}}", marker.method));
            self.push("}");
        }
    }
}

/// The `pub use` lines that re-export imported declarations, in rustfmt's order.
pub fn reexports(plan: &EmissionPlan) -> Vec<(String, String)> {
    let mut items: BTreeSet<(String, String)> = BTreeSet::new();
    for item in &plan.imported {
        items.insert((item.provider.lib_name.clone(), item.function.clone()));
        items.insert((item.provider.lib_name.clone(), item.protocol.clone()));
    }
    let mut result: Vec<(String, String)> = items.into_iter().collect();
    result.sort_by(|a, b| version_compare(&a.0, &b.0).then_with(|| version_compare(&a.1, &b.1)));
    result
}

fn bindings_source(
    plan: &EmissionPlan,
    model: &Value,
    examples: &BTreeMap<String, Rendered>,
) -> Result<String> {
    let mut writer = Writer {
        plan,
        examples,
        known: examples::known_values(plan, model),
        lines: Vec::new(),
    };
    writer.push(format!("// {}", header(model)));
    writer.blank();
    for (lint, reason) in ALLOWED_LINTS {
        writer.push(format!("#![allow({lint})] // {reason}"));
    }
    if plan.uses_btree_map() {
        writer.blank();
        writer.push("use std::collections::BTreeMap;");
    }
    let reexports = reexports(plan);
    if !reexports.is_empty() {
        writer.blank();
        for (library, name) in reexports {
            writer.push(format!("pub use {library}::{name};"));
        }
    }
    writer.declarations();
    if plan.uses_any {
        writer.blank();
        let template = templates::fill("json_value.rs.tmpl", &BTreeMap::new())?;
        writer
            .lines
            .extend(template.trim_end().split('\n').map(str::to_owned));
    }
    let mut types: Vec<&TypePlan> = plan.types.iter().collect();
    types.sort_by(|a, b| a.name.cmp(&b.name));
    for item in types {
        writer.named_type(item);
    }
    Ok(writer.lines.join("\n") + "\n")
}

fn lib_source(plan: &EmissionPlan, model: &Value) -> Result<String> {
    let summary = examples::summary(&plan.package_description);
    let mut text = String::new();
    if !summary.is_empty() {
        text.push_str(&format!("{summary}\n\n"));
    }
    text.push_str(&format!(
        "Runtime Conditions extension: {}",
        plan.target.root_extension
    ));
    let docs = doc_comment(&text, "", "//!", &BTreeMap::new());
    let crate_docs: String = docs
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>()
        + "\n";
    let variables = BTreeMap::from([("header", header(model)), ("crateDocs", crate_docs)]);
    templates::fill("lib.rs.tmpl", &variables)
}

fn markdown(text: &str, examples: &BTreeMap<String, Rendered>) -> Vec<String> {
    let mut lines = Vec::new();
    for segment in examples::split(text.trim()) {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        match segment {
            Segment::Prose(prose) => lines.push(prose),
            Segment::Condition { source, .. } => {
                if let Some(rendered) = examples.get(&source) {
                    lines.push("```rust".to_owned());
                    lines.extend(rendered.lines());
                    lines.push("```".to_owned());
                    lines.push(String::new());
                    lines.push("In a Profile, this declares:".to_owned());
                    lines.push(String::new());
                }
                lines.push("```yaml".to_owned());
                lines.push(dedent(&source).trim().to_owned());
                lines.push("```".to_owned());
            }
        }
    }
    lines
}

/// The README from the extension's documentation, or `None` when undocumented.
fn readme_source(
    plan: &EmissionPlan,
    model: &Value,
    examples: &BTreeMap<String, Rendered>,
) -> Option<String> {
    if !templates::has_readme(plan) {
        return None;
    }
    let target = &plan.target;
    let mut lines = vec![
        format!("<!-- {} -->", header(model)),
        String::new(),
        format!("# {}", target.crate_name),
        String::new(),
    ];
    lines.extend(markdown(&plan.package_description, examples));
    lines.extend([
        String::new(),
        "```toml".to_owned(),
        "[dependencies]".to_owned(),
        format!(
            "{} = {}",
            target.crate_name,
            templates::toml_string(&target.version)
        ),
        "```".to_owned(),
        String::new(),
        format!("Runtime Conditions extension: {}", target.root_extension),
    ]);
    let conditions = reference::conditions(plan, model);
    if !conditions.is_empty() {
        lines.push(String::new());
        lines.extend(conditions);
    }
    let mut declarations: Vec<_> = plan.declarations.iter().collect();
    declarations.sort_by(|a, b| a.function.cmp(&b.function));
    for declaration in declarations {
        lines.push(String::new());
        lines.push(format!("## {}", declaration.function));
        lines.push(String::new());
        lines.push(format!(
            "`{}` declares a `{}` Condition.",
            declaration.function, declaration.kind
        ));
        if !declaration.description.trim().is_empty() {
            lines.push(String::new());
            lines.extend(markdown(&declaration.description, examples));
        }
    }
    // Fields this crate adds to Conditions; fields sharing one description share a section.
    let mut groups: Vec<(String, Vec<examples::FieldDoc>)> = Vec::new();
    for field in examples::condition_field_docs(plan, model) {
        match groups
            .iter_mut()
            .find(|(description, _)| *description == field.description)
        {
            Some((_, fields)) => fields.push(field),
            None => groups.push((field.description.clone(), vec![field])),
        }
    }
    for (description, fields) in groups {
        lines.push(String::new());
        lines.push(format!(
            "## {}",
            fields
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push(String::new());
        for field in &fields {
            let scope = if field.interface_type.is_empty() {
                String::new()
            } else {
                format!(" with interface type `{}`", field.interface_type)
            };
            lines.push(format!(
                "`{}` sets the `{}` field of `{}` Conditions{scope}.",
                field.name, field.path, field.kind
            ));
        }
        lines.push(String::new());
        lines.extend(markdown(&description, examples));
    }
    lines.push(String::new());
    lines.push(
        "Every struct, field and enum variant is documented in the crate documentation.".to_owned(),
    );
    lines.push(String::new());
    let text = lines.join("\n");
    Some(
        text.split('\n')
            .map(|line| line.replace('\t', "    ").trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Every file the emitter writes, by path.
pub fn render_package(plan: &EmissionPlan, model: &Value) -> Result<BTreeMap<String, String>> {
    metadata::check_plan(plan, model)?;
    let examples = examples::render(plan, model);
    let mut files = BTreeMap::new();
    files.insert("Cargo.toml".to_owned(), templates::cargo_toml(plan, model)?);
    files.insert("src/lib.rs".to_owned(), lib_source(plan, model)?);
    files.insert(
        "src/bindings.rs".to_owned(),
        bindings_source(plan, model, &examples)?,
    );
    files.insert(
        metadata::MANIFEST_PATH.to_owned(),
        metadata::render_manifest(plan, model)?,
    );
    if let Some(readme) = readme_source(plan, model, &examples) {
        files.insert("README.md".to_owned(), readme);
    }
    Ok(files)
}

fn url_end(text: &[char], start: usize) -> usize {
    let mut end = start;
    while end < text.len()
        && !text[end].is_whitespace()
        && !matches!(text[end], '<' | '>' | '[' | ']' | '`' | '"')
    {
        end += 1;
    }
    let opened = text[start..end]
        .iter()
        .filter(|character| **character == '(')
        .count();
    while end > start {
        let last = text[end - 1];
        let unbalanced_paren = last == ')' && opened == 0;
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'') || unbalanced_paren {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

fn starts_with(text: &[char], at: usize, prefix: &str) -> bool {
    prefix
        .chars()
        .enumerate()
        .all(|(offset, expected)| text.get(at + offset) == Some(&expected))
}

/// Makes prose safe for rustdoc: outside code spans, `[`, `]`, `<`, and `>`
/// are escaped, bare URLs are wrapped in `<...>`, and Markdown links with a
/// URL are kept.
pub fn escape(text: &str) -> String {
    let characters: Vec<char> = text.replace('\t', "    ").chars().collect();
    let mut result = String::new();
    let mut index = 0;
    let mut code: Option<usize> = None;
    while index < characters.len() {
        let character = characters[index];
        if character == '`' {
            let mut run = 0;
            while characters.get(index + run) == Some(&'`') {
                run += 1;
            }
            match code {
                Some(open) if open == run => code = None,
                None => code = Some(run),
                _ => {}
            }
            result.extend(&characters[index..index + run]);
            index += run;
            continue;
        }
        if code.is_some() {
            result.push(character);
            index += 1;
            continue;
        }
        let url_here = (starts_with(&characters, index, "https://")
            || starts_with(&characters, index, "http://"))
            && (index == 0 || !characters[index - 1].is_alphanumeric());
        if character == '<'
            && (starts_with(&characters, index + 1, "https://")
                || starts_with(&characters, index + 1, "http://"))
        {
            let end = url_end(&characters, index + 1);
            if characters.get(end) == Some(&'>') {
                result.extend(&characters[index..=end]);
                index = end + 1;
                continue;
            }
        }
        if character == '['
            && let Some(end) = markdown_link(&characters, index)
        {
            result.extend(&characters[index..end]);
            index = end;
            continue;
        }
        if url_here {
            let end = url_end(&characters, index);
            result.push('<');
            result.extend(&characters[index..end]);
            result.push('>');
            index = end;
            continue;
        }
        if matches!(character, '[' | ']' | '<' | '>') {
            result.push('\\');
        }
        result.push(character);
        index += 1;
    }
    result
}

/// The end of a Markdown link `[text](http...)` starting at `start`, if any.
fn markdown_link(text: &[char], start: usize) -> Option<usize> {
    let close = (start + 1..text.len()).find(|at| text[*at] == ']' || text[*at] == '[')?;
    if text[close] != ']' || text.get(close + 1) != Some(&'(') {
        return None;
    }
    if !(starts_with(text, close + 2, "https://") || starts_with(text, close + 2, "http://")) {
        return None;
    }
    let end = (close + 2..text.len()).find(|at| text[*at] == ')' || text[*at].is_whitespace())?;
    (text[end] == ')').then_some(end + 1)
}

fn structured(paragraph: &str) -> bool {
    paragraph.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("+ ")
            || trimmed.starts_with('|')
            || trimmed.starts_with('#')
            || trimmed.chars().take_while(char::is_ascii_digit).count() > 0
                && trimmed
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with(". ")
    })
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn fence_marker(line: &str) -> Option<(&'static str, String)> {
    let trimmed = line.trim();
    for marker in ["```", "~~~"] {
        if let Some(rest) = trimmed.strip_prefix(marker)
            && !rest.starts_with(&marker[..1])
        {
            return Some((marker, rest.trim().to_owned()));
        }
    }
    None
}

/// Whether rustdoc reads a fence with this info string as a Rust doc test: it
/// has no language, or only `rust` and rustdoc attributes such as `no_run`.
fn rustdoc_runs(language: &str) -> bool {
    language
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter(|token| !token.is_empty())
        .all(|token| {
            matches!(
                token,
                "rust"
                    | "ignore"
                    | "should_panic"
                    | "no_run"
                    | "compile_fail"
                    | "test_harness"
                    | "standalone_crate"
            ) || token.starts_with("edition")
                || token.starts_with("ignore-")
                || token.starts_with('{')
        })
}

/// Prose as Markdown lines safe for rustdoc. Paragraphs are wrapped at `width`,
/// lists and tables keep their lines, and code fences that rustdoc would run
/// as Rust are tagged `text`.
pub fn prose_lines(text: &str, width: usize) -> Vec<String> {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut index = 0;
    let flush = |paragraph: &mut Vec<String>, blocks: &mut Vec<Vec<String>>| {
        if paragraph.is_empty() {
            return;
        }
        let joined = dedent(&paragraph.join("\n"));
        let block = if structured(&joined) {
            joined
                .split('\n')
                .map(|line| escape(line).trim_end().to_owned())
                .collect()
        } else {
            wrap(&escape(&joined), width)
        };
        blocks.push(block);
        paragraph.clear();
    };
    while index < lines.len() {
        let line = lines[index];
        if let Some((marker, language)) = fence_marker(line) {
            flush(&mut paragraph, &mut blocks);
            let tag = if rustdoc_runs(&language) {
                "text".to_owned()
            } else {
                language
            };
            let mut block = vec![format!("{marker}{tag}")];
            let mut body = Vec::new();
            index += 1;
            while index < lines.len() && !lines[index].trim().starts_with(marker) {
                body.push(lines[index].replace('\t', "    "));
                index += 1;
            }
            block.extend(
                dedent(&body.join("\n"))
                    .split('\n')
                    .map(|item| item.trim_end().to_owned()),
            );
            if body.is_empty() {
                block.truncate(1);
            }
            block.push(marker.to_owned());
            blocks.push(block);
            index += 1;
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else {
            paragraph.push(line.to_owned());
        }
        index += 1;
    }
    flush(&mut paragraph, &mut blocks);
    let mut result = Vec::new();
    for block in blocks {
        if !result.is_empty() {
            result.push(String::new());
        }
        result.extend(block);
    }
    result
}

/// A Rust string literal.
pub fn rust_string(value: &str) -> String {
    let mut result = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            '\0' => result.push_str("\\0"),
            character if character.is_control() => {
                result.push_str(&format!("\\u{{{:x}}}", character as u32))
            }
            character => result.push(character),
        }
    }
    result.push('"');
    result
}

fn occupied_error(key: &str) -> crate::diagnostics::Error {
    fail(
        "output",
        "RCR3001",
        key,
        "output directory must be new or empty and not a symbolic link",
    )
}

/// Writes `files` under `output`, which must be new or empty and not a symbolic
/// link, creating each file new. Returns their paths in order.
pub fn write_files(
    files: &BTreeMap<String, String>,
    plan: &EmissionPlan,
    output: &Path,
) -> Result<Vec<String>> {
    let key = plan.target.package_key.as_str();
    let inspect = || fail("output", "RCR3002", key, "cannot inspect output directory");
    let occupied = match fs::symlink_metadata(output) {
        Ok(metadata) => {
            metadata.file_type().is_symlink()
                || !metadata.is_dir()
                || fs::read_dir(output)
                    .map_err(|_| inspect())?
                    .next()
                    .is_some()
        }
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(_) => return Err(inspect()),
    };
    if occupied {
        return Err(occupied_error(key));
    }
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(output)?;
        for (relative, text) in files {
            let destination = output.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)?;
            file.write_all(text.as_bytes())?;
        }
        Ok(())
    };
    match write() {
        Ok(()) => Ok(files.keys().cloned().collect()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Err(occupied_error(key)),
        Err(_) => Err(fail(
            "output",
            "RCR3002",
            key,
            "cannot write generated package files",
        )),
    }
}

fn chunks(text: &str) -> Vec<(bool, String)> {
    let mut result: Vec<(bool, String)> = Vec::new();
    for character in text.chars() {
        let digit = character.is_ascii_digit();
        match result.last_mut() {
            Some((is_digit, chunk)) if *is_digit && digit => chunk.push(character),
            _ => result.push((digit, character.to_string())),
        }
    }
    result
}

fn rank(character: char) -> (u8, char) {
    if character == '_' {
        (0, character)
    } else {
        (1, character)
    }
}

/// rustfmt's style edition 2024 version sort for names in `use` items: a raw
/// prefix is ignored, `_` sorts first, and digit runs compare as numbers.
pub fn version_compare(left: &str, right: &str) -> Ordering {
    let left_bare = left.strip_prefix("r#").unwrap_or(left);
    let right_bare = right.strip_prefix("r#").unwrap_or(right);
    let left_chunks = chunks(left_bare);
    let right_chunks = chunks(right_bare);
    for (a, b) in left_chunks.iter().zip(&right_chunks) {
        let ordering = match (a.0, b.0) {
            (true, true) => {
                let a_value = a.1.trim_start_matches('0');
                let b_value = b.1.trim_start_matches('0');
                a_value
                    .len()
                    .cmp(&b_value.len())
                    .then_with(|| a_value.cmp(b_value))
                    .then_with(|| b.1.len().cmp(&a.1.len()))
            }
            _ => a.1.chars().map(rank).cmp(b.1.chars().map(rank)),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left_chunks
        .len()
        .cmp(&right_chunks.len())
        .then_with(|| left.cmp(right))
}

/// A piece of example code.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Atom(String),
    /// A prefix such as `&` before a node.
    Prefix(String, Box<Node>),
    /// A call, macro, or array: `open item, item close`.
    List {
        open: String,
        items: Vec<Node>,
        close: String,
    },
    /// A struct literal, with `..Default::default()` when `rest` is set.
    Struct {
        name: String,
        fields: Vec<(String, Node)>,
        rest: bool,
    },
}

pub const REST: &str = "..Default::default()";

impl Node {
    pub fn atom(text: impl Into<String>) -> Node {
        Node::Atom(text.into())
    }

    pub fn call(open: impl Into<String>, items: Vec<Node>, close: impl Into<String>) -> Node {
        Node::List {
            open: open.into(),
            items,
            close: close.into(),
        }
    }

    /// The node on one line.
    pub fn flat(&self) -> String {
        match self {
            Node::Atom(text) => text.clone(),
            Node::Prefix(prefix, inner) => format!("{prefix}{}", inner.flat()),
            Node::List { open, items, close } => {
                format!(
                    "{open}{}{close}",
                    items.iter().map(Node::flat).collect::<Vec<_>>().join(", ")
                )
            }
            Node::Struct { name, fields, rest } => {
                let mut parts: Vec<String> = fields
                    .iter()
                    .map(|(field, value)| format!("{field}: {}", value.flat()))
                    .collect();
                if *rest {
                    parts.push(REST.to_owned());
                }
                if parts.is_empty() {
                    format!("{name} {{}}")
                } else {
                    format!("{name} {{ {} }}", parts.join(", "))
                }
            }
        }
    }

    fn breakable(&self) -> bool {
        match self {
            Node::Atom(_) => false,
            Node::Prefix(_, inner) => inner.breakable(),
            Node::List { items, .. } => !items.is_empty(),
            Node::Struct { fields, rest, .. } => !fields.is_empty() || *rest,
        }
    }

    /// The node laid out within `width` columns. It starts at column `offset`,
    /// and its broken lines are indented from column `indent`.
    pub fn layout(&self, indent: usize, offset: usize, width: usize) -> String {
        let flat = self.flat();
        if !self.breakable() || offset + flat.chars().count() <= width {
            return flat;
        }
        let pad = " ".repeat(indent + 4);
        let end = " ".repeat(indent);
        match self {
            Node::Atom(text) => text.clone(),
            Node::Prefix(prefix, inner) => {
                format!(
                    "{prefix}{}",
                    inner.layout(indent, offset + prefix.chars().count(), width)
                )
            }
            Node::List { open, items, close } => {
                if items.len() == 1 && items[0].breakable() {
                    let start = offset + open.chars().count();
                    let inner = items[0].layout(indent, start, width);
                    let first = inner.lines().next().unwrap_or_default().chars().count();
                    if start + first <= width {
                        return format!("{open}{inner}{close}");
                    }
                }
                let parts: Vec<String> = items
                    .iter()
                    .map(|item| format!("{pad}{},\n", item.layout(indent + 4, indent + 4, width)))
                    .collect();
                format!("{open}\n{}{end}{close}", parts.concat())
            }
            Node::Struct { name, fields, rest } => {
                let mut text = format!("{name} {{\n");
                for (field, value) in fields {
                    let start = indent + 4 + field.chars().count() + 2;
                    text.push_str(&format!(
                        "{pad}{field}: {},\n",
                        value.layout(indent + 4, start, width)
                    ));
                }
                if *rest {
                    text.push_str(&format!("{pad}{REST}\n"));
                }
                text.push_str(&format!("{end}}}"));
                text
            }
        }
    }
}
