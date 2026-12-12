//! Rust names from exact source names, and the symbol allocator that resolves
//! collisions with parent names.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::diagnostics::{Result, fail};

/// How a symbol is spelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// UpperCamelCase: types, enums, variants, and traits.
    Pascal,
    /// snake_case: fields and functions.
    Snake,
    /// The source name as is; it must already be an identifier.
    Exact,
}

/// A request for a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub key: String,
    pub coordinate: String,
    pub source: String,
    pub style: Style,
    pub namespace: Option<String>,
    pub parents: Vec<String>,
    pub fixed: bool,
}

impl Symbol {
    pub fn new(
        key: impl Into<String>,
        coordinate: impl Into<String>,
        source: impl Into<String>,
        style: Style,
    ) -> Self {
        Symbol {
            key: key.into(),
            coordinate: coordinate.into(),
            source: source.into(),
            style,
            namespace: None,
            parents: Vec::new(),
            fixed: false,
        }
    }

    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }

    pub fn in_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = Some(namespace.into());
        self
    }

    pub fn with_parents(mut self, parents: &[String]) -> Self {
        self.parents = parents.to_vec();
        self
    }

    fn space(&self) -> &str {
        self.namespace.as_deref().unwrap_or("module")
    }
}

/// Strict keywords and the reserved words of edition 2024. They become raw identifiers.
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "gen", "macro",
    "override", "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// Keywords that cannot be raw identifiers; they gain a trailing `_`.
const NOT_RAW: &[&str] = &["crate", "self", "Self", "super"];

/// Names taken in the module namespace: the Rust 2024 prelude, the derive names
/// the generated code uses, and the generated helper names.
pub const RESERVED: &[&str] = &[
    "Copy",
    "Send",
    "Sized",
    "Sync",
    "Unpin",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "AsyncFn",
    "AsyncFnMut",
    "AsyncFnOnce",
    "drop",
    "size_of",
    "size_of_val",
    "align_of",
    "align_of_val",
    "Box",
    "ToOwned",
    "Clone",
    "PartialEq",
    "PartialOrd",
    "Eq",
    "Ord",
    "AsRef",
    "AsMut",
    "Into",
    "From",
    "Default",
    "Iterator",
    "Extend",
    "IntoIterator",
    "DoubleEndedIterator",
    "ExactSizeIterator",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "String",
    "ToString",
    "Vec",
    "TryFrom",
    "TryInto",
    "FromIterator",
    "Future",
    "IntoFuture",
    "Debug",
    "Hash",
    "BTreeMap",
    "Declaration",
    "JsonValue",
];

/// The symbol key of the crate's own `Declaration` type.
pub const DECLARATION_KEY: &str = "builtin:Declaration";

static LETTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{Nd}\p{Nl}\p{No}]$").unwrap());
static UPPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Lu}$").unwrap());
static LOWER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Ll}$").unwrap());
static DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Nd}$").unwrap());

fn is(pattern: &Regex, character: char) -> bool {
    let mut buffer = [0u8; 4];
    pattern.is_match(character.encode_utf8(&mut buffer))
}

/// Whether `name` is a keyword or reserved word of Rust 2024.
pub fn is_keyword(name: &str) -> bool {
    KEYWORDS.contains(&name)
}

/// Splits a source name into words: NFKC, then split on anything that is not a
/// letter or digit, before an upper-case letter after a lower-case letter or
/// digit, and before the last upper-case letter of a run followed by a lower-case one.
pub fn tokens(input: &str) -> Vec<String> {
    let points: Vec<char> = input.nfkc().collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    for (index, &point) in points.iter().enumerate() {
        if !is(&LETTER, point) {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
            }
            continue;
        }
        let previous = index.checked_sub(1).map(|at| points[at]);
        let following = points.get(index + 1).copied();
        let upper = is(&UPPER, point);
        let boundary = !current.is_empty()
            && ((upper && previous.is_some_and(|p| is(&LOWER, p) || is(&DIGIT, p)))
                || (upper
                    && previous.is_some_and(|p| is(&UPPER, p))
                    && following.is_some_and(|f| is(&LOWER, f))));
        if boundary {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(point);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn capitalize(part: &str) -> String {
    let mut characters = part.chars();
    match characters.next() {
        Some(first) => format!(
            "{}{}",
            first.to_uppercase(),
            characters.as_str().to_lowercase()
        ),
        None => String::new(),
    }
}

/// Whether `name` is a Rust identifier (a raw one included), after NFC.
pub fn is_identifier(name: &str) -> bool {
    let bare = name.strip_prefix("r#").unwrap_or(name);
    if bare.is_empty() || bare == "_" {
        return false;
    }
    if bare.nfc().collect::<String>() != bare {
        return false;
    }
    let mut characters = bare.chars();
    let first = characters.next().unwrap_or(' ');
    (first == '_' || unicode_ident::is_xid_start(first))
        && characters.all(unicode_ident::is_xid_continue)
        && (name == bare || (is_keyword(bare) && !NOT_RAW.contains(&bare)))
}

/// The Rust name for `source` in `style`, or `RCR2000`.
pub fn rust_name(source: &str, style: Style, coordinate: &str) -> Result<String> {
    let cannot = || {
        fail(
            "rust-naming",
            "RCR2000",
            coordinate,
            format!("cannot derive Rust identifier from '{source}'"),
        )
    };
    if style == Style::Exact {
        return if is_identifier(source) && !is_keyword(source) {
            Ok(source.to_owned())
        } else {
            Err(cannot())
        };
    }
    let parts = tokens(source);
    if parts.is_empty() {
        return Err(cannot());
    }
    let mut name = match style {
        Style::Pascal => parts
            .iter()
            .map(|part| capitalize(part))
            .collect::<String>(),
        _ => parts
            .iter()
            .map(|part| part.to_lowercase())
            .collect::<Vec<_>>()
            .join("_"),
    };
    if name.chars().next().is_some_and(|first| is(&DIGIT, first)) {
        name = format!("{}{name}", if style == Style::Pascal { "X" } else { "x_" });
    }
    if NOT_RAW.contains(&name.as_str()) {
        name.push('_');
    } else if is_keyword(&name) {
        name = format!("r#{name}");
    }
    if !is_identifier(&name) {
        return Err(cannot());
    }
    Ok(name)
}

fn candidate(item: &Symbol, level: usize) -> Result<String> {
    let mut parts: Vec<&str> = item.parents[..level].iter().map(String::as_str).collect();
    parts.reverse();
    parts.push(&item.source);
    rust_name(&parts.join("_"), item.style, &item.coordinate)
}

fn reserved(space: &str, name: &str, group: &[&Symbol]) -> Option<String> {
    if space != "module" || !RESERVED.contains(&name) {
        return None;
    }
    // The crate's own Declaration is the symbol the reserved name stands for.
    if name == "Declaration" && group.iter().all(|item| item.key == DECLARATION_KEY) {
        return None;
    }
    Some(format!("rust-global:{name}"))
}

fn naming_error(package: &str, message: String) -> crate::diagnostics::Error {
    fail("rust-naming", "RCR2001", package, message)
}

/// Gives every symbol a name. Colliding names gain parent names, nearest first,
/// until they differ; fixed symbols never change, so a collision with one fails.
pub fn allocate_symbols(package: &str, symbols: &[Symbol]) -> Result<BTreeMap<String, String>> {
    let mut ordered: Vec<&Symbol> = symbols.iter().collect();
    ordered.sort_by(|a, b| {
        (a.space(), a.coordinate.as_str(), a.key.as_str()).cmp(&(
            b.space(),
            b.coordinate.as_str(),
            b.key.as_str(),
        ))
    });
    let mut keys = std::collections::BTreeSet::new();
    if !ordered.iter().all(|item| keys.insert(item.key.as_str())) {
        return Err(naming_error(
            package,
            "duplicate symbol request key".to_owned(),
        ));
    }
    let mut levels: HashMap<&str, usize> =
        ordered.iter().map(|item| (item.key.as_str(), 0)).collect();
    let max_depth = ordered
        .iter()
        .map(|item| item.parents.len())
        .max()
        .unwrap_or(0);
    let rounds = ordered.len() * (max_depth + 1) + 1;
    for _ in 0..rounds {
        let mut groups: BTreeMap<(String, String), Vec<&Symbol>> = BTreeMap::new();
        for item in &ordered {
            let name = candidate(item, levels[item.key.as_str()])?;
            groups
                .entry((item.space().to_owned(), name))
                .or_default()
                .push(item);
        }
        let mut collisions: Vec<(String, Vec<&Symbol>)> = Vec::new();
        for ((space, name), group) in groups {
            let reserved = reserved(&space, &name, &group);
            if group.len() > 1 || reserved.is_some() {
                let mut pair = group.clone();
                pair.sort_by(|a, b| a.coordinate.cmp(&b.coordinate));
                let fixed = group.iter().any(|item| item.fixed);
                if let (Some(reserved), true) = (&reserved, fixed) {
                    return Err(naming_error(
                        package,
                        format!(
                            "symbol '{name}' conflicts: {} and {reserved}",
                            group[0].coordinate
                        ),
                    ));
                }
                if fixed {
                    return Err(naming_error(
                        package,
                        format!(
                            "fixed symbol '{name}' conflicts: {} and {}",
                            pair[0].coordinate, pair[1].coordinate
                        ),
                    ));
                }
                collisions.push((name, group));
            }
        }
        if collisions.is_empty() {
            let mut result = BTreeMap::new();
            for item in &ordered {
                result.insert(
                    item.key.clone(),
                    candidate(item, levels[item.key.as_str()])?,
                );
            }
            return Ok(result);
        }
        for (name, group) in &collisions {
            for item in group {
                let level = levels[item.key.as_str()];
                if level == item.parents.len() {
                    let mut pair = group.clone();
                    pair.sort_by(|a, b| a.coordinate.cmp(&b.coordinate));
                    let other = if pair.len() > 1 {
                        pair[1].coordinate.clone()
                    } else {
                        format!("rust-global:{name}")
                    };
                    return Err(naming_error(
                        package,
                        format!(
                            "symbol '{name}' conflicts after full path: {} and {other}",
                            pair[0].coordinate
                        ),
                    ));
                }
                levels.insert(item.key.as_str(), level + 1);
            }
        }
    }
    Err(naming_error(
        package,
        "symbol allocation did not converge".to_owned(),
    ))
}
