//! The package target: which crate to generate and how it is published. The
//! target is checked against `package-target.schema.yaml`; only cross-field rules
//! are written here.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jsonschema::Validator;

use crate::diagnostics::{Result, fail, fail_at};
use crate::model::{self, Failure};
use crate::naming;
use crate::yamlio;

pub const API: &str = "runtimeconditions.io/rust-package-target/v1alpha1";
pub const KIND: &str = "RuntimeConditionsRustPackageTarget";

const TARGET_SCHEMA: &str = include_str!("../package-target.schema.yaml");

/// The package-target schema validator. `RC_PACKAGE_TARGET_SCHEMA` names another file.
pub fn target_validator() -> Result<Validator> {
    let unavailable = || {
        fail(
            "package-config",
            "RCR1006",
            "package-target",
            "package target schema is unavailable",
        )
    };
    let source =
        model::schema_text("RC_PACKAGE_TARGET_SCHEMA", TARGET_SCHEMA).map_err(|_| unavailable())?;
    model::validator(&source).ok_or_else(unavailable)
}

static DEPENDENCY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/dependencies/\d+(?:/\w+)?$").unwrap());

/// A direct extension dependency and the crate that provides it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub extension: String,
    pub crate_name: String,
    pub lib_name: String,
    pub version: String,
    pub version_range: Option<String>,
}

/// The package target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageTarget {
    pub package_key: String,
    pub root_extension: String,
    pub crate_name: String,
    pub lib_name: String,
    pub version: String,
    pub source_directory: String,
    pub minimum_rust_version: String,
    pub publication_mode: String,
    pub repository_url: String,
    pub registry_id: Option<String>,
    pub dependencies: Vec<Dependency>,
    pub emitter_sha256: String,
}

struct Described {
    code: &'static str,
    message: String,
    pointer: String,
}

fn config_error(message: impl Into<String>, pointer: impl Into<String>) -> Described {
    Described {
        code: "RCR1006",
        message: message.into(),
        pointer: pointer.into(),
    }
}

fn describe(error: &Failure) -> Described {
    let path = error.pointer.as_str();
    let registry = || {
        config_error(
            "registryId is required exactly for registry publication",
            "/registryId",
        )
    };
    match error.keyword.as_str() {
        "required" => {
            let missing = &error.property;
            if path.is_empty() {
                return if missing == "registryId" {
                    registry()
                } else {
                    config_error(
                        format!("missing required field '{missing}'"),
                        format!("/{missing}"),
                    )
                };
            }
            return config_error(
                format!("missing dependency field '{missing}'"),
                format!("{path}/{missing}"),
            );
        }
        "additionalProperties" => {
            let extra = &error.property;
            return if path.is_empty() {
                config_error(format!("unknown field '{extra}'"), format!("/{extra}"))
            } else {
                config_error(
                    format!("unknown dependency field '{extra}'"),
                    format!("{path}/{extra}"),
                )
            };
        }
        "if" | "not" => return registry(),
        _ => {}
    }
    match path {
        "/apiVersion" | "/kind" => config_error("unsupported target apiVersion or kind", ""),
        "/sourceDirectory" => Described {
            code: "RCR1007",
            message: "source directory does not match package key".to_owned(),
            pointer: path.to_owned(),
        },
        "/minimumRustVersion" => Described {
            code: "RCR1008",
            message: "unsupported minimum Rust version".to_owned(),
            pointer: path.to_owned(),
        },
        "/emitterSha256" => config_error(
            "emitterSha256 must be a 64-character lowercase SHA-256 of the emitter tool",
            path,
        ),
        "/version" => config_error("unsupported package version", path),
        "/publicationMode" => config_error("unsupported publication mode", path),
        "/repositoryUrl" => config_error("repositoryUrl must use https", path),
        "/dependencies" => config_error("dependencies must be a sequence", path),
        _ if DEPENDENCY.is_match(path) => config_error(
            if path.split('/').count() == 3 {
                "dependency must be a mapping"
            } else {
                "invalid dependency package metadata"
            },
            path,
        ),
        _ => config_error(
            format!("invalid {}", path.rsplit('/').next().unwrap_or_default()),
            path,
        ),
    }
}

fn rank(error: &Failure) -> u8 {
    if !error.pointer.is_empty() {
        return 3;
    }
    match error.keyword.as_str() {
        "required" if error.property == "registryId" => 2,
        "required" => 0,
        "additionalProperties" => 1,
        "if" | "not" => 2,
        _ => 3,
    }
}

fn sort_key(error: &Failure) -> String {
    format!(
        "{}{}{}{}",
        rank(error),
        error.property,
        error.pointer,
        error.keyword
    )
}

/// The first schema failure in the shared order: missing root fields, unknown
/// root fields, the registry rule, then everything else by path.
pub fn first_failure(failures: &[Failure]) -> Option<&Failure> {
    failures.iter().min_by_key(|failure| sort_key(failure))
}

fn string(value: &Map<String, Value>, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Whether a library name is a valid, non-keyword lib name for a crate.
fn lib_matches(crate_name: &str, lib_name: &str) -> bool {
    crate_name.replace('-', "_") == lib_name
}

/// Checks a target value against the schema and the cross-field rules.
pub fn from_value(value: &Map<String, Value>) -> Result<PackageTarget> {
    let validator = target_validator()?;
    let failures = model::failures(&validator, &Value::Object(value.clone()));
    let coordinate = value
        .get("packageKey")
        .and_then(Value::as_str)
        .unwrap_or("package-target")
        .to_owned();
    if let Some(first) = first_failure(&failures) {
        let described = describe(first);
        return Err(fail_at(
            "package-config",
            described.code,
            &coordinate,
            described.message,
            &described.pointer,
        ));
    }
    let package_key = string(value, "packageKey");
    let crate_name = string(value, "crateName");
    let lib_name = string(value, "libName");
    let config = |message: &str, pointer: &str| {
        fail_at("package-config", "RCR1006", &package_key, message, pointer)
    };
    if string(value, "sourceDirectory") != format!("bindings/{package_key}/rust") {
        return Err(fail_at(
            "package-config",
            "RCR1007",
            &package_key,
            "source directory does not match package key",
            "/sourceDirectory",
        ));
    }
    if !lib_matches(&crate_name, &lib_name) {
        return Err(config(
            "libName must equal crateName with '-' replaced by '_'",
            "/libName",
        ));
    }
    if naming::is_keyword(&lib_name) {
        return Err(config("libName must not be a Rust keyword", "/libName"));
    }
    let mut dependencies = Vec::new();
    let mut seen = BTreeSet::new();
    let mut crates = BTreeSet::new();
    let entries = value
        .get("dependencies")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (index, entry) in entries.iter().enumerate() {
        let pointer = format!("/dependencies/{index}");
        let entry = entry.as_object().cloned().unwrap_or_default();
        let extension = string(&entry, "extension");
        if !seen.insert(extension.clone()) {
            return Err(config(
                &format!("duplicate dependency '{extension}'"),
                &pointer,
            ));
        }
        let dependency_crate = string(&entry, "crateName");
        let dependency_lib = string(&entry, "libName");
        if !lib_matches(&dependency_crate, &dependency_lib) || naming::is_keyword(&dependency_lib) {
            return Err(config("invalid dependency package metadata", &pointer));
        }
        if !crates.insert(dependency_crate.clone()) {
            return Err(config(
                "multiple direct extensions use the same crate name",
                "/dependencies",
            ));
        }
        dependencies.push(Dependency {
            extension,
            crate_name: dependency_crate,
            lib_name: dependency_lib,
            version: string(&entry, "version"),
            version_range: entry
                .get("versionRange")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    Ok(PackageTarget {
        package_key: package_key.clone(),
        root_extension: string(value, "rootExtension"),
        crate_name,
        lib_name,
        version: string(value, "version"),
        source_directory: string(value, "sourceDirectory"),
        minimum_rust_version: string(value, "minimumRustVersion"),
        publication_mode: string(value, "publicationMode"),
        repository_url: string(value, "repositoryUrl"),
        registry_id: value
            .get("registryId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        dependencies,
        emitter_sha256: string(value, "emitterSha256"),
    })
}

/// Loads and checks a package target file.
pub fn load(path: &Path) -> Result<PackageTarget> {
    from_value(&yamlio::load(path, false)?)
}
