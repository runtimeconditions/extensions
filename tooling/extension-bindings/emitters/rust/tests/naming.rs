//! Rust names: tokens, styles, keywords, collisions, and reserved names.

use runtimeconditions_binding_emitter_rust::diagnostics::Error;
use runtimeconditions_binding_emitter_rust::naming::{Style, Symbol, allocate_symbols, rust_name};

fn message(error: Error) -> String {
    match error {
        Error::Diagnostic(diagnostic) => format!("{} {}", diagnostic.code, diagnostic.message),
        Error::Message(text) => text,
    }
}

#[test]
fn names_come_from_tokens_in_pascal_and_snake_case() {
    let cases = [
        ("base_url", Style::Pascal, "BaseUrl"),
        ("base_url", Style::Snake, "base_url"),
        ("HTTPServer", Style::Pascal, "HttpServer"),
        ("requestBody Schema", Style::Snake, "request_body_schema"),
        ("key-value", Style::Pascal, "KeyValue"),
        ("GET", Style::Pascal, "Get"),
        ("3d", Style::Pascal, "X3d"),
        ("3d", Style::Snake, "x_3d"),
        ("Ünï cøde", Style::Pascal, "ÜnïCøde"),
        ("café", Style::Snake, "café"),
    ];
    for (source, style, expected) in cases {
        assert_eq!(rust_name(source, style, "c").unwrap(), expected, "{source}");
    }
}

#[test]
fn keywords_become_raw_identifiers_or_gain_an_underscore() {
    assert_eq!(rust_name("type", Style::Snake, "c").unwrap(), "r#type");
    assert_eq!(rust_name("match", Style::Snake, "c").unwrap(), "r#match");
    assert_eq!(rust_name("gen", Style::Snake, "c").unwrap(), "r#gen");
    assert_eq!(rust_name("self", Style::Snake, "c").unwrap(), "self_");
    assert_eq!(rust_name("crate", Style::Snake, "c").unwrap(), "crate_");
    assert_eq!(rust_name("super", Style::Snake, "c").unwrap(), "super_");
    assert_eq!(rust_name("self", Style::Pascal, "c").unwrap(), "Self_");
}

#[test]
fn a_source_without_letters_or_digits_has_no_name() {
    let error = rust_name("💥", Style::Pascal, "coordinate").unwrap_err();
    assert_eq!(
        message(error),
        "RCR2000 cannot derive Rust identifier from '💥'"
    );
    assert!(rust_name("---", Style::Snake, "c").is_err());
}

#[test]
fn exact_names_must_already_be_identifiers() {
    assert_eq!(
        rust_name("rc_marker_0123", Style::Exact, "c").unwrap(),
        "rc_marker_0123"
    );
    assert!(rust_name("not-valid", Style::Exact, "c").is_err());
    assert!(rust_name("type", Style::Exact, "c").is_err());
}

#[test]
fn collisions_gain_parent_names_nearest_first() {
    let parents = |items: &[&str]| {
        items
            .iter()
            .map(|item| (*item).to_owned())
            .collect::<Vec<_>>()
    };
    let names = allocate_symbols(
        "pkg",
        &[
            Symbol::new("a", "c1", "mode", Style::Pascal)
                .with_parents(&parents(&["http", "service"])),
            Symbol::new("b", "c2", "mode", Style::Pascal)
                .with_parents(&parents(&["grpc", "service"])),
        ],
    )
    .unwrap();
    assert_eq!(names["a"], "HttpMode");
    assert_eq!(names["b"], "GrpcMode");
}

#[test]
fn a_collision_after_the_full_path_stops_emission() {
    let parents = vec!["x".to_owned()];
    let error = allocate_symbols(
        "pkg",
        &[
            Symbol::new("a", "c1", "mode", Style::Pascal).with_parents(&parents),
            Symbol::new("b", "c2", "Mode", Style::Pascal).with_parents(&parents),
        ],
    )
    .unwrap_err();
    let text = message(error);
    assert!(
        text.starts_with("RCR2001 ") && text.contains("after full path"),
        "{text}"
    );
}

#[test]
fn fixed_symbols_and_reserved_names_are_never_renamed() {
    let error = allocate_symbols(
        "pkg",
        &[
            Symbol::new("a", "c1", "service", Style::Snake).fixed(),
            Symbol::new("b", "c2", "Service", Style::Snake).fixed(),
        ],
    )
    .unwrap_err();
    assert!(message(error).contains("fixed symbol"));
    for reserved in [
        "Option",
        "Vec",
        "Box",
        "drop",
        "BTreeMap",
        "JsonValue",
        "Declaration",
        "Debug",
    ] {
        let style = if reserved == "drop" {
            Style::Snake
        } else {
            Style::Pascal
        };
        let error =
            allocate_symbols("pkg", &[Symbol::new("a", "c1", reserved, style)]).unwrap_err();
        assert!(
            message(error).contains(&format!("rust-global:{reserved}")),
            "{reserved}"
        );
    }
    // The crate's own Declaration is allowed.
    let names = allocate_symbols(
        "pkg",
        &[Symbol::new(
            "builtin:Declaration",
            "rust:Declaration",
            "Declaration",
            Style::Exact,
        )
        .fixed()],
    )
    .unwrap();
    assert_eq!(names["builtin:Declaration"], "Declaration");
    // Names in another namespace do not collide with reserved names.
    let names = allocate_symbols(
        "pkg",
        &[Symbol::new("a", "c1", "option", Style::Pascal).in_namespace("enum:x")],
    )
    .unwrap();
    assert_eq!(names["a"], "Option");
    let error = allocate_symbols(
        "pkg",
        &[
            Symbol::new("a", "c1", "x", Style::Pascal),
            Symbol::new("a", "c2", "y", Style::Pascal),
        ],
    )
    .unwrap_err();
    assert!(message(error).contains("duplicate symbol request key"));
}

#[test]
fn allocation_does_not_depend_on_input_order() {
    let symbols = vec![
        Symbol::new("a", "c1", "mode", Style::Pascal).with_parents(&["http".to_owned()]),
        Symbol::new("b", "c2", "mode", Style::Pascal).with_parents(&["grpc".to_owned()]),
        Symbol::new("c", "c3", "other", Style::Snake),
    ];
    let forward = allocate_symbols("pkg", &symbols).unwrap();
    let mut reversed = symbols.clone();
    reversed.reverse();
    assert_eq!(forward, allocate_symbols("pkg", &reversed).unwrap());
}
