//! Strict YAML loading with the shared rules of the binding emitters: a size
//! limit, one document, a mapping root, string keys, no duplicate keys, finite
//! numbers, node and nesting limits, and YAML 1.2 core scalars. The binding
//! model must also be UTF-8 without BOM with LF line ends and one trailing
//! newline, and may not contain comments, anchors, aliases, or tags.
//!
//! Also the small, deterministic YAML writer for the binding manifest.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use saphyr_parser::{Event, Parser, ScalarStyle, Span};
use serde_json::{Map, Number, Value};

use crate::diagnostics::{Result, fail};

pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_NODES: usize = 1_000_000;
pub const MAX_DEPTH: usize = 256;
pub const MAX_ALIASES: usize = 100;

const BAD_MODEL_BYTES: &str =
    "binding model must use UTF-8 without BOM and LF with one trailing newline";
const BAD_MODEL_NODES: &str = "binding model may not contain YAML anchors, aliases, or tags";

static INTEGER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-+]?[0-9]+$").unwrap());
static OCTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0o[0-7]+$").unwrap());
static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0x[0-9a-fA-F]+$").unwrap());
static FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?$").unwrap()
});
static INFINITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?\.(?:inf|Inf|INF)$").unwrap());
static NAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.(?:nan|NaN|NAN)$").unwrap());

/// Reads at most `limit` bytes, so an oversized or endless input is never held whole.
fn read_at_most(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut data = Vec::new();
    file.take(limit).read_to_end(&mut data)?;
    Ok(data)
}

fn reason(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        std::io::ErrorKind::IsADirectory => "EISDIR",
        _ => "unreadable",
    }
}

fn check_model_bytes(data: &[u8], coordinate: &str) -> Result<()> {
    let bom = data.starts_with(&[0xef, 0xbb, 0xbf]);
    let bad = bom
        || data.contains(&0x0d)
        || data.last() != Some(&0x0a)
        || (data.len() > 1 && data[data.len() - 2] == 0x0a);
    if bad {
        return Err(fail("input", "RCR1002", coordinate, BAD_MODEL_BYTES));
    }
    Ok(())
}

fn first_line(message: &str) -> String {
    message.lines().next().unwrap_or(message).to_owned()
}

/// An owned parser event, kept so the document can be checked before it is built.
enum Node {
    Scalar {
        value: String,
        plain: bool,
        anchor: usize,
        tag: Option<String>,
    },
    Alias(usize),
    SequenceStart(usize),
    MappingStart(usize),
    End,
}

struct Scan {
    nodes: Vec<Node>,
    documents: usize,
}

fn input_error(coordinate: &str, message: impl Into<String>) -> crate::diagnostics::Error {
    fail("input", "RCR1002", coordinate, message)
}

fn scan(source: &str, model: bool, coordinate: &str) -> Result<Scan> {
    let mut parser = Parser::new_from_str(source);
    let mut nodes = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut documents = 0;
    let mut count = 0;
    let mut aliases = 0;
    let mut depth = 0usize;
    while let Some(next) = parser.next_event() {
        let (event, span) =
            next.map_err(|error| input_error(coordinate, first_line(&error.to_string())))?;
        let node = match event {
            Event::DocumentStart(_) => {
                documents += 1;
                continue;
            }
            Event::Alias(id) => {
                count += 1;
                aliases += 1;
                if model {
                    return Err(input_error(
                        coordinate,
                        "binding model may not contain YAML aliases",
                    ));
                }
                if aliases > MAX_ALIASES {
                    return Err(input_error(coordinate, "YAML alias limit exceeded"));
                }
                Node::Alias(id)
            }
            Event::Scalar(value, style, anchor, tag) => {
                count += 1;
                spans.push(span);
                if model && (anchor > 0 || tag.is_some()) {
                    return Err(input_error(coordinate, BAD_MODEL_NODES));
                }
                Node::Scalar {
                    value: value.into_owned(),
                    plain: style == ScalarStyle::Plain,
                    anchor,
                    tag: tag.map(|tag| format!("{}{}", tag.handle, tag.suffix)),
                }
            }
            Event::SequenceStart(anchor, ref tag) | Event::MappingStart(anchor, ref tag) => {
                count += 1;
                depth += 1;
                if model && (anchor > 0 || tag.is_some()) {
                    return Err(input_error(coordinate, BAD_MODEL_NODES));
                }
                if tag.is_some() {
                    return Err(input_error(coordinate, "unsupported YAML tag"));
                }
                if matches!(event, Event::SequenceStart(..)) {
                    Node::SequenceStart(anchor)
                } else {
                    Node::MappingStart(anchor)
                }
            }
            Event::SequenceEnd | Event::MappingEnd => {
                depth = depth.saturating_sub(1);
                Node::End
            }
            _ => continue,
        };
        if count > MAX_NODES {
            return Err(input_error(coordinate, "YAML node limit exceeded"));
        }
        if depth > MAX_DEPTH {
            return Err(input_error(coordinate, "YAML nesting limit exceeded"));
        }
        nodes.push(node);
    }
    if model {
        check_comments(source, &spans, coordinate)?;
    }
    Ok(Scan { nodes, documents })
}

/// A `#` outside every scalar starts a comment: the model has no anchors, tags,
/// or directives, where `#` could otherwise appear.
fn check_comments(source: &str, spans: &[Span], coordinate: &str) -> Result<()> {
    let marks: Vec<usize> = source
        .chars()
        .enumerate()
        .filter(|(_, character)| *character == '#')
        .map(|(index, _)| index)
        .collect();
    if marks.is_empty() {
        return Ok(());
    }
    let mut ranges: Vec<(usize, usize)> = spans
        .iter()
        .map(|span| (span.start.index(), span.end.index()))
        .collect();
    ranges.sort_unstable();
    for mark in marks {
        let position = ranges.partition_point(|(start, _)| *start <= mark);
        let covered = position > 0 && mark < ranges[position - 1].1;
        if !covered {
            return Err(input_error(
                coordinate,
                "binding model may not contain YAML comments",
            ));
        }
    }
    Ok(())
}

fn resolve_scalar(value: &str, plain: bool, tag: Option<&str>, coordinate: &str) -> Result<Value> {
    match tag {
        None if !plain => return Ok(Value::String(value.to_owned())),
        None => {}
        Some("!!str") => return Ok(Value::String(value.to_owned())),
        Some("!!int" | "!!float" | "!!bool" | "!!null") => {}
        Some(_) => return Err(input_error(coordinate, "unsupported YAML tag")),
    }
    match value {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        _ => {}
    }
    if INTEGER.is_match(value) {
        let digits = value.strip_prefix('+').unwrap_or(value);
        if let Ok(number) = digits.parse::<i64>() {
            return Ok(Value::Number(number.into()));
        }
        if let Ok(number) = digits.parse::<u64>() {
            return Ok(Value::Number(number.into()));
        }
        return Err(input_error(coordinate, "YAML integer is out of range"));
    }
    if OCTAL.is_match(value) || HEX.is_match(value) {
        let (digits, radix) = if let Some(rest) = value.strip_prefix("0o") {
            (rest, 8)
        } else {
            (&value[2..], 16)
        };
        return u64::from_str_radix(digits, radix)
            .map(|number| Value::Number(number.into()))
            .map_err(|_| input_error(coordinate, "YAML integer is out of range"));
    }
    if INFINITY.is_match(value) || NAN.is_match(value) {
        return Err(input_error(coordinate, "non-finite YAML number"));
    }
    if FLOAT.is_match(value) {
        let number: f64 = value
            .parse()
            .map_err(|_| input_error(coordinate, "non-finite YAML number"))?;
        return Number::from_f64(number)
            .map(Value::Number)
            .ok_or_else(|| input_error(coordinate, "non-finite YAML number"));
    }
    if tag.is_some() {
        return Err(input_error(coordinate, "unsupported YAML tag"));
    }
    Ok(Value::String(value.to_owned()))
}

struct Builder<'a> {
    nodes: &'a [Node],
    position: usize,
    anchors: HashMap<usize, Value>,
    count: usize,
    coordinate: &'a str,
}

impl Builder<'_> {
    fn counted(&mut self, value: &Value) -> Result<()> {
        fn size(value: &Value) -> usize {
            match value {
                Value::Array(items) => 1 + items.iter().map(size).sum::<usize>(),
                Value::Object(entries) => 1 + entries.values().map(size).sum::<usize>(),
                _ => 1,
            }
        }
        self.count += size(value);
        if self.count > MAX_NODES {
            return Err(input_error(
                self.coordinate,
                "decoded YAML node limit exceeded",
            ));
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(input_error(
                self.coordinate,
                "decoded YAML nesting limit exceeded",
            ));
        }
        let index = self.position;
        self.position += 1;
        match &self.nodes[index] {
            Node::Scalar {
                value,
                plain,
                anchor,
                tag,
            } => {
                let resolved = resolve_scalar(value, *plain, tag.as_deref(), self.coordinate)?;
                self.count += 1;
                if *anchor > 0 {
                    self.anchors.insert(*anchor, resolved.clone());
                }
                Ok(resolved)
            }
            Node::Alias(id) => {
                let value = self
                    .anchors
                    .get(id)
                    .cloned()
                    .ok_or_else(|| input_error(self.coordinate, "unknown YAML alias"))?;
                self.counted(&value)?;
                Ok(value)
            }
            Node::SequenceStart(anchor) => {
                let anchor = *anchor;
                self.count += 1;
                let mut items = Vec::new();
                while !matches!(self.nodes[self.position], Node::End) {
                    items.push(self.value(depth + 1)?);
                }
                self.position += 1;
                let value = Value::Array(items);
                if anchor > 0 {
                    self.anchors.insert(anchor, value.clone());
                }
                Ok(value)
            }
            Node::MappingStart(anchor) => {
                let anchor = *anchor;
                self.count += 1;
                let mut entries = Map::new();
                while !matches!(self.nodes[self.position], Node::End) {
                    let key = self.value(depth + 1)?;
                    let Value::String(key) = key else {
                        return Err(input_error(
                            self.coordinate,
                            "YAML mapping keys must be strings",
                        ));
                    };
                    let value = self.value(depth + 1)?;
                    if entries.insert(key, value).is_some() {
                        return Err(input_error(self.coordinate, "Map keys must be unique"));
                    }
                }
                self.position += 1;
                let value = Value::Object(entries);
                if anchor > 0 {
                    self.anchors.insert(anchor, value.clone());
                }
                Ok(value)
            }
            Node::End => Err(input_error(self.coordinate, "YAML document is empty")),
        }
    }
}

/// Parses YAML text with the shared profile. `model` selects the strict model profile.
pub fn parse(source: &str, model: bool, coordinate: &str) -> Result<Value> {
    let scanned = scan(source, model, coordinate)?;
    if scanned.documents == 0 {
        return Err(input_error(coordinate, "YAML document is empty"));
    }
    if scanned.documents > 1 {
        return Err(input_error(
            coordinate,
            "YAML input must contain exactly one document",
        ));
    }
    let mut builder = Builder {
        nodes: &scanned.nodes,
        position: 0,
        anchors: HashMap::new(),
        count: 0,
        coordinate,
    };
    builder.value(0)
}

/// Loads a YAML file whose root must be a mapping. `model` selects the strict
/// binding-model profile and the `model` coordinate; otherwise the coordinate is
/// `package-target`.
pub fn load(path: &Path, model: bool) -> Result<Map<String, Value>> {
    let coordinate = if model { "model" } else { "package-target" };
    let data = read_at_most(path, MAX_BYTES + 1).map_err(|error| {
        fail(
            "input",
            "RCR1001",
            coordinate,
            format!("cannot read YAML input: {}", reason(&error)),
        )
    })?;
    if data.len() as u64 > MAX_BYTES {
        return Err(fail(
            "input",
            "RCR1001",
            coordinate,
            "YAML input exceeds 64 MiB",
        ));
    }
    if model {
        check_model_bytes(&data, coordinate)?;
    }
    let source =
        String::from_utf8(data).map_err(|_| input_error(coordinate, "input is not valid UTF-8"))?;
    match parse(&source, model, coordinate)? {
        Value::Object(map) => Ok(map),
        Value::Null => Err(input_error(coordinate, "YAML document is empty")),
        _ => Err(input_error(coordinate, "YAML document must be a mapping")),
    }
}

/// Parses YAML text without the model profile, for schemas and examples.
pub fn parse_lenient(source: &str) -> Option<Value> {
    parse(source, false, "yaml").ok()
}

/// A YAML value for the manifest writer: two-space indentation, list items
/// indented under their key, empty lists as `[]`, and a string quoted only
/// when it would not read back as the same string.
#[derive(Clone, Debug, PartialEq)]
pub enum Yaml {
    Str(String),
    Bool(bool),
    Map(Vec<(String, Yaml)>),
    List(Vec<Yaml>),
}

impl Yaml {
    pub fn str(value: impl Into<String>) -> Yaml {
        Yaml::Str(value.into())
    }

    pub fn map(entries: Vec<(&str, Yaml)>) -> Yaml {
        Yaml::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }
}

static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[-+]?(?:\.[0-9][0-9_]*|[0-9][0-9_]*(?:\.[0-9_]*)?)(?:[eE][-+]?[0-9]+)?|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN)|0x[0-9a-fA-F_]+|0o[0-7_]+|0b[01_]+|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+(?:\.[0-9_]*)?)$",
    )
    .unwrap()
});

/// A YAML 1.1 timestamp, such as `2024-06-20`, which YAML 1.1 readers load as a
/// date.
static TIMESTAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}(?:[Tt \t].*)?$").unwrap());

const WORDS: &[&str] = &[
    "~", "null", "Null", "NULL", "true", "True", "TRUE", "false", "False", "FALSE", "y", "Y",
    "yes", "Yes", "YES", "n", "N", "no", "No", "NO", "on", "On", "ON", "off", "Off", "OFF", "=",
    "<<",
];

const INDICATORS: &[char] = &[
    '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`',
];

/// Whether a string must be quoted to read back as itself under YAML 1.2 and 1.1.
fn needs_quotes(value: &str) -> bool {
    value.is_empty()
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace)
        || value.chars().any(char::is_control)
        || value.contains(": ")
        || value.contains(" #")
        || value.ends_with(':')
        || value.starts_with(INDICATORS)
        || WORDS.contains(&value)
        || NUMBER.is_match(value)
        || TIMESTAMP.is_match(value)
}

/// A scalar as written in YAML.
pub fn scalar(value: &str) -> String {
    if needs_quotes(value) {
        serde_json::to_string(value).unwrap_or_default()
    } else {
        value.to_owned()
    }
}

fn inline(value: &Yaml) -> Option<String> {
    match value {
        Yaml::Str(text) => Some(scalar(text)),
        Yaml::Bool(flag) => Some(flag.to_string()),
        Yaml::List(items) if items.is_empty() => Some("[]".to_owned()),
        Yaml::Map(entries) if entries.is_empty() => Some("{}".to_owned()),
        _ => None,
    }
}

fn block(value: &Yaml) -> Vec<String> {
    let mut lines = Vec::new();
    match value {
        Yaml::Map(entries) => {
            for (key, item) in entries {
                match inline(item) {
                    Some(text) => lines.push(format!("{}: {text}", scalar(key))),
                    None => {
                        lines.push(format!("{}:", scalar(key)));
                        lines.extend(block(item).into_iter().map(|line| format!("  {line}")));
                    }
                }
            }
        }
        Yaml::List(items) => {
            for item in items {
                match inline(item) {
                    Some(text) => lines.push(format!("- {text}")),
                    None => {
                        for (index, line) in block(item).into_iter().enumerate() {
                            lines.push(if index == 0 {
                                format!("- {line}")
                            } else {
                                format!("  {line}")
                            });
                        }
                    }
                }
            }
        }
        _ => lines.extend(inline(value)),
    }
    lines
}

/// The document as YAML text, each line ending in LF.
pub fn render(value: &Yaml) -> String {
    block(value)
        .into_iter()
        .map(|line| format!("{line}\n"))
        .collect()
}
