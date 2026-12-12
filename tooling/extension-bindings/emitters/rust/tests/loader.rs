//! The input rules for the binding model and the package target.

mod support;

use std::path::Path;

use runtimeconditions_binding_emitter_rust::diagnostics::{Diagnostic, Error, Result};
use runtimeconditions_binding_emitter_rust::{model, target, yamlio};

fn good_model() -> String {
    std::fs::read_to_string(support::model_path("01-owned-kind-interface")).unwrap()
}

fn good_target() -> String {
    std::fs::read_to_string(support::emitter().join("testdata/package-target.yaml")).unwrap()
}

fn with_file<T>(content: &[u8], check: impl FnOnce(&Path) -> T) -> T {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input.yaml");
    std::fs::write(&path, content).unwrap();
    check(&path)
}

fn diagnostic<T: std::fmt::Debug>(result: Result<T>) -> Diagnostic {
    match result {
        Err(Error::Diagnostic(diagnostic)) => *diagnostic,
        other => panic!("expected a diagnostic, got {other:?}"),
    }
}

fn expect_model(content: &str, code: &str, message: &str) {
    let found = with_file(content.as_bytes(), |path| diagnostic(model::load(path)));
    assert_eq!(found.code, code, "{content:.60}: {found}");
    assert!(
        found.message.contains(message),
        "{found} does not mention {message}"
    );
}

fn expect_target(content: &str, code: &str, message: &str) {
    let found = with_file(content.as_bytes(), |path| diagnostic(target::load(path)));
    assert_eq!(found.code, code, "{found}");
    assert!(
        found.message.contains(message),
        "{found} does not mention {message}"
    );
}

#[test]
fn the_committed_model_loads() {
    let value = with_file(good_model().as_bytes(), |path| model::load(path).unwrap());
    assert_eq!(value["kind"], "RuntimeConditionsBindingModel");
}

#[test]
fn a_model_rejects_bom_crlf_and_wrong_trailing_newlines() {
    let good = good_model();
    for content in [
        format!("\u{feff}{good}"),
        good.replace('\n', "\r\n"),
        good.trim_end_matches('\n').to_owned(),
        format!("{good}\n"),
    ] {
        expect_model(&content, "RCR1002", "without BOM and LF");
    }
}

#[test]
fn a_model_rejects_comments_anchors_aliases_tags_and_duplicate_keys() {
    let good = good_model();
    let kind = "kind: RuntimeConditionsBindingModel";
    expect_model(
        &good.replace(kind, &format!("{kind} # note")),
        "RCR1002",
        "comments",
    );
    expect_model(&format!("# leading\n{good}"), "RCR1002", "comments");
    expect_model(
        &good.replace(kind, "kind: &a RuntimeConditionsBindingModel"),
        "RCR1002",
        "anchors",
    );
    expect_model(
        &good.replace(kind, "kind: !!str RuntimeConditionsBindingModel"),
        "RCR1002",
        "tags",
    );
    expect_model(&format!("{good}{kind}\n"), "RCR1002", "unique");
    expect_model("x: &a 1\ny: *a\n", "RCR1002", "");
    // A `#` inside a scalar is not a comment.
    let quoted = good.replace("version: 0.1.0", "version: 0.1.0\n        note: 'a # b'");
    let found = with_file(quoted.as_bytes(), |path| diagnostic(model::load(path)));
    assert_eq!(found.code, "RCR1003", "{found}");
}

#[test]
fn a_model_rejects_empty_multi_document_non_mapping_and_bad_scalars() {
    expect_model("\n", "RCR1002", "empty");
    expect_model("a: 1\n---\nb: 2\n", "RCR1002", "exactly one document");
    expect_model("- 1\n- 2\n", "RCR1002", "mapping");
    expect_model("1: x\n", "RCR1002", "keys must be strings");
    expect_model("a: .nan\n", "RCR1002", "non-finite");
    expect_model("a: 99999999999999999999999\n", "RCR1002", "out of range");
    expect_model("a: <<\n", "RCR1004", "apiVersion");
}

#[test]
fn a_missing_file_is_unreadable_input() {
    let found = diagnostic(model::load(Path::new("/nonexistent/model.yaml")));
    assert_eq!(
        (found.code.as_str(), found.message.as_str()),
        ("RCR1001", "cannot read YAML input: ENOENT")
    );
}

#[test]
fn an_oversized_input_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("big.yaml");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(64 * 1024 * 1024 + 1).unwrap();
    let found = diagnostic(model::load(&path));
    assert_eq!(
        (found.code.as_str(), found.message.as_str()),
        ("RCR1001", "YAML input exceeds 64 MiB")
    );
}

#[test]
fn unsupported_model_versions_and_shapes_have_distinct_codes() {
    let good = good_model();
    let api = "apiVersion: runtimeconditions.io/binding-model/v1alpha1";
    expect_model(
        &good.replace(api, "apiVersion: runtimeconditions.io/binding-model/v9"),
        "RCR1004",
        "",
    );
    expect_model(
        &good.replace("kind: RuntimeConditionsBindingModel", "kind: Other"),
        "RCR1005",
        "",
    );
    expect_model(&format!("{good}surprise: true\n"), "RCR1003", "");
}

#[test]
fn package_targets_are_checked_field_by_field() {
    let base = good_target();
    assert_eq!(
        with_file(base.as_bytes(), |path| target::load(path).unwrap()).crate_name,
        "runtimeconditions-conformance-owned-kind-interface"
    );
    let empty = with_file(format!("{base}dependencies: []\n").as_bytes(), |path| {
        target::load(path).unwrap()
    });
    assert!(empty.dependencies.is_empty());
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "packageKey: conformance-owned-kind-interface",
            "packageKey: Bad_Key",
            "RCR1006",
            "",
        ),
        (
            "crateName: runtimeconditions-conformance-owned-kind-interface",
            "crateName: 'Bad Name'",
            "RCR1006",
            "",
        ),
        (
            "libName: runtimeconditions_conformance_owned_kind_interface",
            "libName: other",
            "RCR1006",
            "libName must equal crateName",
        ),
        ("version: 1.0.0", "version: '1.0'", "RCR1006", "version"),
        (
            "sourceDirectory: bindings/conformance-owned-kind-interface/rust",
            "sourceDirectory: bindings/other/rust",
            "RCR1007",
            "",
        ),
        (
            "minimumRustVersion: '1.85'",
            "minimumRustVersion: '1.84'",
            "RCR1008",
            "",
        ),
        (
            "minimumRustVersion: '1.85'",
            "minimumRustVersion: '1.85.0'",
            "RCR1008",
            "",
        ),
        (
            "publicationMode: github-tag",
            "publicationMode: registry",
            "RCR1006",
            "registryId",
        ),
        (
            "publicationMode: github-tag",
            "publicationMode: other",
            "RCR1006",
            "",
        ),
        (
            "repositoryUrl: https://github.com/runtimeconditions/extensions",
            "repositoryUrl: http://example.com/x",
            "RCR1006",
            "https",
        ),
        (
            "kind: RuntimeConditionsRustPackageTarget",
            "kind: Other",
            "RCR1006",
            "",
        ),
    ];
    for (from, to, code, message) in cases {
        assert!(base.contains(from), "{from}");
        expect_target(&base.replace(from, to), code, message);
    }
    expect_target(
        &format!("{base}extra: 1\n"),
        "RCR1006",
        "unknown field 'extra'",
    );
    let without_url: String = base
        .lines()
        .filter(|line| !line.starts_with("repositoryUrl:"))
        .map(|line| format!("{line}\n"))
        .collect();
    expect_target(&without_url, "RCR1006", "missing required field");
    expect_target(
        &format!("{base}emitterSha256: nothex\n"),
        "RCR1006",
        "emitterSha256",
    );
    expect_target(
        &format!("{base}registryId: crates-io\n"),
        "RCR1006",
        "registryId",
    );
    let dependency = |entry: &str| format!("{base}dependencies:\n{entry}");
    expect_target(
        &dependency(
            "  - extension: a\n    crateName: dep\n    libName: dep\n    version: 1.0.0\n  - extension: a\n    crateName: dep2\n    libName: dep2\n    version: 1.0.0\n",
        ),
        "RCR1006",
        "duplicate dependency",
    );
    expect_target(
        &dependency("  - extension: a\n    crateName: dep\n    libName: dep\n"),
        "RCR1006",
        "missing dependency field",
    );
    expect_target(
        &dependency("  - extension: a\n    crateName: Bad\n    libName: dep\n    version: 1.0.0\n"),
        "RCR1006",
        "invalid dependency",
    );
    expect_target(
        &dependency(
            "  - extension: a\n    crateName: dep-x\n    libName: dep_y\n    version: 1.0.0\n",
        ),
        "RCR1006",
        "",
    );
    expect_target(&dependency("  - bad\n"), "RCR1006", "mapping");
    expect_target(
        &base.replace(
            "libName: runtimeconditions_conformance_owned_kind_interface",
            "libName: runtimeconditions_conformance_owned_kind_interface\nextra: [",
        ),
        "RCR1002",
        "",
    );
}

#[test]
fn the_manifest_writer_quotes_strings_that_yaml_1_1_reads_as_other_types() {
    for value in [
        "2024-06-20",
        "2024-6-2",
        "2024-06-20T10:00:00Z",
        "=",
        "1.85",
        "yes",
        "0x1",
    ] {
        assert_eq!(yamlio::scalar(value), format!("\"{value}\""), "{value}");
    }
    for value in ["0.4.0", "r#type", "()", "v2024-06-20", "2024-06"] {
        assert_eq!(yamlio::scalar(value), value, "{value}");
    }
}
