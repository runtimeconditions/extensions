//! The emitter's pins equal the shared toolchain lock, the schemas accept what
//! the emitter writes, and `Cargo.toml` follows the package target.

mod support;

use std::collections::BTreeMap;
use std::process::Command;

use runtimeconditions_binding_emitter_rust::metadata::MANIFEST_PATH;
use runtimeconditions_binding_emitter_rust::{model, plan, source, target, yamlio};
use serde_json::Value;

fn lock() -> Value {
    let text = std::fs::read_to_string(support::tooling().join("toolchain.lock.yaml")).unwrap();
    yamlio::parse_lenient(&text).unwrap()["languages"]["rust"].clone()
}

/// The `=` pins of `[dependencies]` and `[dev-dependencies]` in Cargo.toml.
fn cargo_pins() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(support::emitter().join("Cargo.toml")).unwrap();
    let pin =
        regex::Regex::new(r#"^([A-Za-z0-9_-]+) = (?:"=([^"]+)"|\{ version = "=([^"]+)".*\})$"#)
            .unwrap();
    let mut section = "";
    let mut result = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        if section == "[dependencies]" || section == "[dev-dependencies]" {
            if line.trim().is_empty() {
                continue;
            }
            let captures = pin
                .captures(line)
                .unwrap_or_else(|| panic!("dependency is not pinned exactly: {line}"));
            let version = captures
                .get(2)
                .or_else(|| captures.get(3))
                .unwrap()
                .as_str();
            result.insert(captures[1].to_owned(), version.to_owned());
        }
    }
    result
}

/// Package versions in Cargo.lock.
fn locked() -> BTreeMap<String, Vec<String>> {
    let text = std::fs::read_to_string(support::emitter().join("Cargo.lock")).unwrap();
    let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name = String::new();
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("name = ") {
            name = value.trim_matches('"').to_owned();
        } else if let Some(value) = line.strip_prefix("version = ") {
            result
                .entry(name.clone())
                .or_default()
                .push(value.trim_matches('"').to_owned());
        }
    }
    result
}

#[test]
fn the_dependency_pins_equal_the_toolchain_lock() {
    let lock = lock();
    assert_eq!(lock["packageManager"], "cargo");
    let mut tools: BTreeMap<String, String> = lock["tools"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, version)| (name.clone(), version.as_str().unwrap().to_owned()))
        .collect();
    tools.remove("rustfmt").unwrap();
    tools.remove("clippy").unwrap();
    assert_eq!(cargo_pins(), tools);
    let locked = locked();
    for (name, version) in &tools {
        assert!(
            locked
                .get(name)
                .is_some_and(|versions| versions.contains(version)),
            "{name} {version} is not in Cargo.lock"
        );
    }
}

#[test]
fn the_toolchain_file_equals_the_toolchain_lock() {
    let lock = lock();
    let text = std::fs::read_to_string(support::emitter().join("rust-toolchain.toml")).unwrap();
    let channel = format!(
        "channel = \"{}\"",
        lock["languageVersion"].as_str().unwrap()
    );
    assert!(
        text.lines().any(|line| line == channel),
        "rust-toolchain.toml must have {channel}"
    );
    assert!(text.contains("\"rustfmt\"") && text.contains("\"clippy\""));
}

#[test]
fn the_installed_tools_match_the_toolchain_lock() {
    let lock = lock();
    let version =
        |command: &mut Command| String::from_utf8(command.output().unwrap().stdout).unwrap();
    let rustc = version(Command::new("rustc").arg("--version"));
    assert!(
        rustc.starts_with(&format!(
            "rustc {} ",
            lock["languageVersion"].as_str().unwrap()
        )),
        "{rustc}"
    );
    let rustfmt = version(Command::new("rustfmt").arg("--version"));
    assert!(
        rustfmt.starts_with(&format!(
            "rustfmt {}",
            lock["tools"]["rustfmt"].as_str().unwrap()
        )),
        "{rustfmt}"
    );
    let clippy = version(Command::new("cargo").args(["clippy", "--version"]));
    assert!(
        clippy.starts_with(&format!(
            "clippy {}",
            lock["tools"]["clippy"].as_str().unwrap()
        )),
        "{clippy}"
    );
}

#[test]
fn the_emitter_identity_comes_from_cargo() {
    use runtimeconditions_binding_emitter_rust::metadata::{EMITTER_NAME, EMITTER_VERSION};
    assert_eq!(EMITTER_NAME, "runtimeconditions-binding-emitter-rust");
    assert_eq!(EMITTER_VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn every_emitted_manifest_validates_against_the_shared_binding_manifest_schema() {
    let validator = support::manifest_validator();
    let mut packages = support::conformance_packages();
    packages.extend(support::real_packages());
    for package in &packages {
        let manifest = yamlio::parse_lenient(&package.files[MANIFEST_PATH]).unwrap();
        let failures = model::failures(&validator, &manifest);
        assert!(
            failures.is_empty(),
            "{}: manifest is not valid: {:?}",
            package.key,
            failures.first().map(|failure| &failure.message)
        );
        let target = &package.plan.target;
        assert_eq!(
            manifest["package"],
            serde_json::json!({
                "language": "rust",
                "coordinate": target.crate_name,
                "name": target.lib_name,
                "version": target.version,
                "minimumRustVersion": target.minimum_rust_version,
            }),
            "{}",
            package.key
        );
        assert_eq!(
            manifest["generated"]["emitter"],
            format!(
                "runtimeconditions-binding-emitter-rust@sha256:{}",
                support::DIGEST
            ),
            "{}",
            package.key
        );
    }
}

#[test]
fn the_manifest_schema_keeps_each_languages_identity_separate() {
    let validator = support::manifest_validator();
    let package = &support::conformance_packages()[0];
    let manifest = yamlio::parse_lenient(&package.files[MANIFEST_PATH]).unwrap();
    let mut without = manifest.clone();
    without["package"]
        .as_object_mut()
        .unwrap()
        .remove("minimumRustVersion");
    assert!(
        !model::failures(&validator, &without).is_empty(),
        "minimumRustVersion is required for rust"
    );
    let mut other = manifest.clone();
    other["package"]["language"] = Value::String("typescript".to_owned());
    assert!(
        !model::failures(&validator, &other).is_empty(),
        "a rust manifest is not a typescript manifest"
    );
}

#[test]
fn the_package_target_schema_accepts_the_test_target() {
    let text =
        std::fs::read_to_string(support::emitter().join("testdata/package-target.yaml")).unwrap();
    let mut value = yamlio::parse_lenient(&text).unwrap();
    value["emitterSha256"] = Value::String(support::DIGEST.to_owned());
    let validator = target::target_validator().unwrap();
    assert!(model::failures(&validator, &value).is_empty());
}

#[test]
fn cargo_toml_follows_the_target_and_dependency_ranges_default_to_the_caret() {
    let package = support::conformance_packages()
        .into_iter()
        .find(|package| package.crate_name == "rc-conformance-transitive-closure")
        .unwrap();
    let header = runtimeconditions_binding_emitter_rust::metadata::header(&package.model);
    assert_eq!(
        package.files["Cargo.toml"],
        format!(
            r#"# {header}
[package]
name = "rc-conformance-transitive-closure"
version = "1.0.0"
edition = "2024"
rust-version = "1.85"
description = "Runtime Conditions Rust bindings: rc-conformance-transitive-closure"
license = "Apache-2.0"
repository = "https://github.com/runtimeconditions/extensions"
publish = false
include = [
    "/src/**/*.rs",
    "/runtimeconditions/**",
    "/runtimeconditions.file-manifest.yaml",
    "/README.md",
]

[lib]
name = "rc_conformance_transitive_closure"
path = "src/lib.rs"

[dependencies]
rc-provider-transitive-closure-0 = "^1.0.0"
"#
        )
    );
    // A range set in the target replaces the caret, and a registry target may
    // only be published to that registry.
    let mut target = package.plan.target.clone();
    target.dependencies[0].version_range = Some(">=1.0.0, <3.0.0".to_owned());
    target.publication_mode = "registry".to_owned();
    target.registry_id = Some("crates-io".to_owned());
    let plan = plan::build(&package.model, &target).unwrap();
    let files = source::render_package(&plan, &package.model).unwrap();
    let cargo = &files["Cargo.toml"];
    assert!(cargo.contains("\npublish = [\"crates-io\"]\n"), "{cargo}");
    assert!(
        cargo.ends_with(
            "\n[dependencies]\nrc-provider-transitive-closure-0 = \">=1.0.0, <3.0.0\"\n"
        ),
        "{cargo}"
    );
}
