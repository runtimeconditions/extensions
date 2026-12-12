//! The README's "Conditions" reference: one collapsible entry per interface
//! type and per condition field the crate defines, listing every field a user
//! can set, its type, whether it is required, what it means, and its values.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::examples::{self, root_type};
use crate::model::{self, list, text};
use crate::plan::{EmissionPlan, Kind, TypeExpr, TypePlan};

struct Row {
    path: String,
    rust_type: String,
    required: bool,
    description: String,
}

/// Prose of a description on one line, without examples, safe in a table cell.
fn cell(text: &str) -> String {
    examples::flat(text).replace('|', "\\|")
}

fn rows(plan: &EmissionPlan, start: &TypePlan) -> Vec<Row> {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stack = BTreeSet::new();
    stack.insert(start.name.clone());
    visit(plan, start, "", &mut stack, &mut seen, &mut result);
    result
}

/// The enum a field's values come from, directly or through an alias or a list.
fn enum_of<'a>(
    plan: &'a EmissionPlan,
    expression: &TypeExpr,
    through: &BTreeSet<String>,
) -> Option<&'a TypePlan> {
    if expression.kind == "array" {
        return enum_of(plan, &expression.args[0], through);
    }
    let target = plan.type_of(expression)?;
    if through.contains(&target.name) {
        return None;
    }
    match target.kind {
        Kind::Enum => Some(target),
        Kind::Alias => {
            let mut next = through.clone();
            next.insert(target.name.clone());
            enum_of(plan, target.expression.as_ref()?, &next)
        }
        Kind::Object => None,
    }
}

/// The objects nested under a field, with the path suffix that reaches them.
fn nested<'a>(
    plan: &'a EmissionPlan,
    expression: &TypeExpr,
    suffix: &str,
    through: &BTreeSet<String>,
) -> Vec<(&'a TypePlan, String)> {
    match expression.kind.as_str() {
        "array" => return nested(plan, &expression.args[0], &format!("{suffix}[]"), through),
        "map" => return nested(plan, &expression.args[0], &format!("{suffix}.*"), through),
        "union" => {
            return expression
                .args
                .iter()
                .flat_map(|item| nested(plan, item, suffix, through))
                .collect();
        }
        _ => {}
    }
    let Some(target) = plan.type_of(expression) else {
        return Vec::new();
    };
    if through.contains(&target.name) {
        return Vec::new();
    }
    match target.kind {
        Kind::Object => vec![(target, suffix.to_owned())],
        Kind::Alias => {
            let mut next = through.clone();
            next.insert(target.name.clone());
            match &target.expression {
                Some(expression) => nested(plan, expression, suffix, &next),
                None => Vec::new(),
            }
        }
        Kind::Enum => Vec::new(),
    }
}

fn visit(
    plan: &EmissionPlan,
    current: &TypePlan,
    prefix: &str,
    stack: &mut BTreeSet<String>,
    seen: &mut BTreeSet<String>,
    result: &mut Vec<Row>,
) {
    for field in &current.fields {
        let path = format!("{prefix}{}", field.name);
        if !seen.insert(path.clone()) {
            continue;
        }
        let mut description = cell(&field.description);
        if let Some(values) = enum_of(plan, &field.expr, &BTreeSet::new()) {
            let mut parts: Vec<String> = Vec::new();
            if !description.is_empty() {
                parts.push(description.clone());
            }
            parts.push("Values:".to_owned());
            for member in &values.members {
                let meaning = cell(&member.description);
                parts.push(if meaning.is_empty() {
                    format!("`{}`", member.value)
                } else {
                    format!("`{}`: {meaning}", member.value)
                });
            }
            description = parts.join("<br>");
        }
        result.push(Row {
            path: path.clone(),
            rust_type: field.annotation.clone(),
            required: field.required,
            description,
        });
        for (child, suffix) in nested(plan, &field.expr, "", &BTreeSet::new()) {
            if stack.contains(&child.name) {
                continue;
            }
            stack.insert(child.name.clone());
            visit(
                plan,
                child,
                &format!("{path}{suffix}."),
                stack,
                seen,
                result,
            );
            stack.remove(&child.name);
        }
    }
}

/// The first sentence of a description's summary.
fn headline(text: &str) -> String {
    let first = examples::summary(text);
    let characters: Vec<char> = first.chars().collect();
    for (index, character) in characters.iter().enumerate() {
        if *character == '.'
            && characters
                .get(index + 1)
                .is_none_or(|next| next.is_whitespace())
        {
            return characters[..=index].iter().collect();
        }
    }
    first
}

fn article(word: &str) -> &'static str {
    if word
        .chars()
        .next()
        .is_some_and(|first| "aeiouAEIOU".contains(first))
    {
        "an"
    } else {
        "a"
    }
}

fn entry(plan: &EmissionPlan, heading: &str, sentence: &str, item: &TypePlan) -> Vec<String> {
    let mut lines = vec![
        "<details>".to_owned(),
        format!("<summary>{heading}</summary>"),
        String::new(),
        sentence.to_owned(),
        String::new(),
    ];
    let table = rows(plan, item);
    if table.is_empty() {
        lines.push("It has no fields to set.".to_owned());
        lines.push(String::new());
    } else {
        lines.push("| Field | Type | Required | Description |".to_owned());
        lines.push("| --- | --- | --- | --- |".to_owned());
        for row in table {
            lines.push(format!(
                "| `{}` | `{}` | {} | {} |",
                row.path,
                row.rust_type.replace('|', "\\|"),
                if row.required { "yes" } else { "no" },
                row.description
            ));
        }
        lines.push(String::new());
    }
    lines.push("</details>".to_owned());
    lines
}

fn ordered<'a>(items: &'a [Value], root: &str, scope_key: &str) -> Vec<&'a Value> {
    let mut result: Vec<&Value> = items
        .iter()
        .filter(|item| text(item, "owner") == root)
        .collect();
    result.sort_by_key(|item| format!("{}\0{}", text(item, "kind"), text(item, scope_key)));
    result
}

/// The README's collapsible reference of every interface and condition field.
pub fn conditions(plan: &EmissionPlan, model: &Value) -> Vec<String> {
    let root = model::root(model);
    let mut entries: Vec<Vec<String>> = Vec::new();
    for item in ordered(model::vocabulary(model, "interfaces"), root, "type") {
        let kind = text(item, "kind");
        let interface_type = text(item, "type");
        let Some(found) = root_type(plan, model, kind, interface_type, interface_type) else {
            continue;
        };
        let about = headline(text(item, "description"));
        let heading = format!(
            "<b>{kind}</b> · <code>{interface_type}</code>{}",
            if about.is_empty() {
                String::new()
            } else {
                format!(": {about}")
            }
        );
        let sentence = format!(
            "`{}` is the `interface` of {} `{kind}` Condition.",
            found.name,
            article(kind)
        );
        entries.push(entry(plan, &heading, &sentence, found));
    }
    for item in ordered(
        model::vocabulary(model, "conditionFields"),
        root,
        "interfaceType",
    ) {
        let kind = text(item, "kind");
        let path = text(item, "path");
        let segments = list(item, "segments");
        let source = segments
            .last()
            .map(|segment| text(segment, "name"))
            .unwrap_or(path);
        let interface_type = text(item, "interfaceType");
        let Some(found) = root_type(plan, model, kind, interface_type, source) else {
            continue;
        };
        let scope = if interface_type.is_empty() {
            String::new()
        } else {
            format!(" · <code>{interface_type}</code>")
        };
        let about = headline(text(item, "description"));
        let heading = format!(
            "<code>{path}</code> on <b>{kind}</b>{scope}{}",
            if about.is_empty() {
                String::new()
            } else {
                format!(": {about}")
            }
        );
        let sentence = format!(
            "`{}` sets the `{path}` field of {} `{kind}` Condition.",
            found.name,
            article(kind)
        );
        entries.push(entry(plan, &heading, &sentence, found));
    }
    if entries.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![
        "## Conditions".to_owned(),
        String::new(),
        "Every Condition part this crate defines, with the fields you can set. Select a line to open it.".to_owned(),
    ];
    for item in entries {
        lines.push(String::new());
        lines.extend(item);
    }
    lines
}
