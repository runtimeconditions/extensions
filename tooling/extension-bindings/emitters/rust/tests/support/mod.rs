//! Shared test helpers: paths, targets, emitted packages, and the checks every
//! emitted package gets.
#![allow(dead_code)]

pub mod exercise;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use runtimeconditions_binding_emitter_rust::metadata::MANIFEST_PATH;
use runtimeconditions_binding_emitter_rust::model::{self, list, text};
use runtimeconditions_binding_emitter_rust::plan::{self, EmissionPlan};
use runtimeconditions_binding_emitter_rust::source;
use runtimeconditions_binding_emitter_rust::target::{self, Dependency, PackageTarget};
use runtimeconditions_binding_emitter_rust::verification;
use serde_json::Value;

/// The emitter digest the tests use.
pub const DIGEST: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

/// The version every test crate has.
pub const VERSION: &str = "1.0.0";

pub fn emitter() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn tooling() -> PathBuf {
    emitter().join("../..")
}

pub fn repository() -> PathBuf {
    tooling().join("../..")
}

pub fn models() -> PathBuf {
    tooling().join("model/conformance/expected")
}

/// The binary built by Cargo for the integration tests.
pub fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_runtimeconditions-binding-emitter-rust"))
}

/// The conformance cases with a binding model, in order.
pub fn cases() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(models())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            models()
                .join(name)
                .join("runtimeconditions.binding-model.yaml")
                .is_file()
        })
        .collect();
    names.sort();
    names
}

pub fn model_path(case: &str) -> PathBuf {
    models()
        .join(case)
        .join("runtimeconditions.binding-model.yaml")
}

pub fn load_model(path: &Path) -> Value {
    model::load(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The test target from `testdata/package-target.yaml`, with the test digest.
pub fn base_target() -> PackageTarget {
    let mut target = target::load(&emitter().join("testdata/package-target.yaml")).unwrap();
    target.emitter_sha256 = DIGEST.to_owned();
    target
}

/// A case name without its number: `01-owned-kind-interface` is `owned-kind-interface`.
pub fn short(case: &str) -> &str {
    case.split_once('-').map(|(_, rest)| rest).unwrap_or(case)
}

pub fn direct_dependencies(model: &Value) -> Vec<String> {
    let root = model::root(model);
    list(model, "extensions")
        .iter()
        .find(|item| text(item, "id") == root)
        .map(|item| {
            list(item, "dependencies")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// One crate to generate: its names, model, plan, and files.
pub struct Package {
    pub key: String,
    pub crate_name: String,
    pub lib_name: String,
    pub model: Value,
    pub plan: EmissionPlan,
    pub files: BTreeMap<String, String>,
}

/// A target for a model with the given crate names and providers (extension to crate name).
pub fn target_for(
    key: &str,
    crate_name: &str,
    model: &Value,
    providers: &BTreeMap<String, String>,
) -> PackageTarget {
    let mut target = base_target();
    target.package_key = key.to_owned();
    target.source_directory = format!("bindings/{key}/rust");
    target.crate_name = crate_name.to_owned();
    target.lib_name = crate_name.replace('-', "_");
    target.root_extension = model::root(model).to_owned();
    target.version = VERSION.to_owned();
    target.dependencies = direct_dependencies(model)
        .into_iter()
        .map(|extension| {
            let name = providers
                .get(&extension)
                .cloned()
                .unwrap_or_else(|| format!("unresolved-{}", extension.len()));
            Dependency {
                extension,
                lib_name: name.replace('-', "_"),
                crate_name: name,
                version: VERSION.to_owned(),
                version_range: None,
            }
        })
        .collect();
    target
}

pub fn package(
    key: &str,
    crate_name: &str,
    model: Value,
    providers: &BTreeMap<String, String>,
) -> Package {
    let target = target_for(key, crate_name, &model, providers);
    let plan = plan::build(&model, &target).unwrap_or_else(|error| panic!("{key}: {error}"));
    let files =
        source::render_package(&plan, &model).unwrap_or_else(|error| panic!("{key}: {error}"));
    Package {
        key: key.to_owned(),
        crate_name: crate_name.to_owned(),
        lib_name: crate_name.replace('-', "_"),
        model,
        plan,
        files,
    }
}

pub fn conformance_crate(case: &str) -> String {
    format!("rc-conformance-{}", short(case))
}

/// The stub crate name for a case's direct dependency that is not another case.
pub fn stub_crate(case: &str, index: usize) -> String {
    format!("rc-provider-{}-{index}", short(case))
}

/// The providers of a conformance case: another case's crate when that case is
/// the dependency, otherwise a stub crate.
pub fn conformance_providers(case: &str, model: &Value) -> BTreeMap<String, String> {
    let roots: BTreeMap<String, String> = cases()
        .into_iter()
        .map(|other| {
            (
                model::root(&load_model(&model_path(&other))).to_owned(),
                conformance_crate(&other),
            )
        })
        .collect();
    direct_dependencies(model)
        .into_iter()
        .enumerate()
        .map(|(index, extension)| {
            let name = roots
                .get(&extension)
                .cloned()
                .unwrap_or_else(|| stub_crate(case, index));
            (extension, name)
        })
        .collect()
}

/// Every conformance case as a package.
pub fn conformance_packages() -> Vec<Package> {
    cases()
        .into_iter()
        .map(|case| {
            let model = load_model(&model_path(&case));
            let providers = conformance_providers(&case, &model);
            package(
                &format!("conformance-{}", short(&case)),
                &conformance_crate(&case),
                model,
                &providers,
            )
        })
        .collect()
}

/// The first-party binding models committed for Go, by package key.
pub fn real_model_paths() -> BTreeMap<String, PathBuf> {
    let mut result = BTreeMap::new();
    for entry in std::fs::read_dir(repository().join("bindings")).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().join("go/runtimeconditions.binding-model.yaml");
        if path.is_file() {
            result.insert(entry.file_name().to_string_lossy().into_owned(), path);
        }
    }
    result
}

/// The first-party models as packages, providers before the crates that use them.
pub fn real_packages() -> Vec<Package> {
    let models: BTreeMap<String, Value> = real_model_paths()
        .into_iter()
        .map(|(key, path)| (key, load_model(&path)))
        .collect();
    let roots: BTreeMap<String, String> = models
        .iter()
        .map(|(key, model)| {
            (
                model::root(model).to_owned(),
                format!("runtimeconditions-{key}"),
            )
        })
        .collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut result = Vec::new();
    while done.len() < models.len() {
        let before = done.len();
        for (key, model) in &models {
            if done.contains(key) {
                continue;
            }
            let dependencies = direct_dependencies(model);
            let ready = dependencies.iter().all(|extension| {
                roots.get(extension).is_some_and(|name| {
                    done.contains(name.trim_start_matches("runtimeconditions-"))
                })
            });
            if !ready {
                continue;
            }
            let providers: BTreeMap<String, String> = dependencies
                .iter()
                .map(|extension| (extension.clone(), roots[extension].clone()))
                .collect();
            result.push(package(
                key,
                &format!("runtimeconditions-{key}"),
                model.clone(),
                &providers,
            ));
            done.insert(key.clone());
        }
        assert!(
            done.len() > before,
            "first-party models have a dependency that is not committed"
        );
    }
    result
}

/// Writes files under a directory.
pub fn write_tree(directory: &Path, files: &BTreeMap<String, String>) {
    for (relative, text) in files {
        let path = directory.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// Every file under a directory, by path relative to it.
pub fn snapshot(directory: &Path) -> BTreeMap<String, String> {
    fn visit(root: &Path, current: &Path, result: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(root, &path, result);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                result.insert(relative, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut result = BTreeMap::new();
    visit(directory, directory, &mut result);
    result
}

/// Checks the text rules every emitted file follows.
pub fn check_text(path: &str, text: &str, digest: &str) {
    let header = format!(
        "Code generated by runtimeconditions-binding-emitter-rust {} from model {digest}; DO NOT EDIT.",
        env!("CARGO_PKG_VERSION")
    );
    let first = text.lines().next().unwrap_or_default();
    let expected = if path.ends_with(".rs") {
        format!("// {header}")
    } else if path.ends_with(".md") {
        format!("<!-- {header} -->")
    } else {
        format!("# {header}")
    };
    assert_eq!(first, expected, "{path} header");
    assert!(
        text.ends_with('\n') && !text.ends_with("\n\n"),
        "{path} must end with one newline"
    );
    assert!(
        !text.contains('\r') && !text.contains('\t'),
        "{path} has a carriage return or a tab"
    );
    for (number, line) in text.lines().enumerate() {
        assert_eq!(
            line,
            line.trim_end(),
            "{path}:{} has trailing white space",
            number + 1
        );
    }
}

/// The workspace directory for a test, inside the emitter's target directory.
pub fn work_directory(name: &str) -> PathBuf {
    let directory = emitter().join("target/rc-tests").join(name);
    if directory.exists() {
        std::fs::remove_dir_all(&directory).unwrap();
    }
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// A package target as YAML, for the command line.
pub fn target_yaml(target: &PackageTarget) -> String {
    let mut text = format!(
        "apiVersion: runtimeconditions.io/rust-package-target/v1alpha1\nkind: RuntimeConditionsRustPackageTarget\npackageKey: {}\nrootExtension: '{}'\ncrateName: {}\nlibName: {}\nversion: '{}'\nsourceDirectory: {}\nminimumRustVersion: '{}'\npublicationMode: {}\nrepositoryUrl: '{}'\n",
        target.package_key,
        target.root_extension,
        target.crate_name,
        target.lib_name,
        target.version,
        target.source_directory,
        target.minimum_rust_version,
        target.publication_mode,
        target.repository_url,
    );
    if let Some(registry) = &target.registry_id {
        text.push_str(&format!("registryId: '{registry}'\n"));
    }
    if !target.dependencies.is_empty() {
        text.push_str("dependencies:\n");
        for item in &target.dependencies {
            text.push_str(&format!(
                "  - extension: '{}'\n    crateName: {}\n    libName: {}\n    version: '{}'\n",
                item.extension, item.crate_name, item.lib_name, item.version
            ));
            if let Some(range) = &item.version_range {
                text.push_str(&format!("    versionRange: '{range}'\n"));
            }
        }
    }
    text.push_str(&format!("emitterSha256: {}\n", target.emitter_sha256));
    text
}

/// Checks one emitted package: the plan and files are the same on a second
/// run, the file inventory, the text rules, writing, and `verify`. Returns the
/// emitted files.
pub fn check_package(package: &Package, work: &Path) -> BTreeMap<String, String> {
    let plan = plan::build(&package.model, &package.plan.target).unwrap();
    assert_eq!(
        plan, package.plan,
        "{}: plans differ between runs",
        package.key
    );
    let files = source::render_package(&plan, &package.model).unwrap();
    assert_eq!(
        files, package.files,
        "{}: output differs between runs",
        package.key
    );
    let mut inventory: Vec<&str> = package.files.keys().map(String::as_str).collect();
    inventory.retain(|path| *path != "README.md");
    assert_eq!(
        inventory,
        ["Cargo.toml", MANIFEST_PATH, "src/bindings.rs", "src/lib.rs"],
        "{}",
        package.key
    );
    let digest = model::digest(&package.model);
    for (path, text) in &package.files {
        check_text(path, text, digest);
    }
    let output = work.join(&package.key);
    let written = source::write_files(&package.files, &package.plan, &output).unwrap();
    assert_eq!(written, package.files.keys().cloned().collect::<Vec<_>>());
    assert_eq!(snapshot(&output), package.files);
    let api = verification::verify(&package.plan, &output, &package.model).unwrap();
    assert_eq!(api, verification::expected_api(&package.plan));
    package.files.clone()
}

/// Emits a package three times through the command line, each run in its own
/// process with its own hash seeds, checks that every run writes the files the
/// library renders, and verifies the first. The model is passed as JSON, which
/// is also YAML 1.2.
pub fn check_command_line_emissions(package: &Package, work: &Path) {
    let target = work.join(format!("{}.yaml", package.key));
    std::fs::write(&target, target_yaml(&package.plan.target)).unwrap();
    let model = work.join(format!("{}.model.json", package.key));
    let mut text = serde_json::to_string_pretty(&package.model).unwrap();
    text.push('\n');
    std::fs::write(&model, text).unwrap();
    for run in 0..3 {
        let output = work.join(format!("{}-{run}", package.key));
        let result = std::process::Command::new(binary())
            .args(["emit", "--model"])
            .arg(&model)
            .arg("--package-config")
            .arg(&target)
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}: {}",
            package.key,
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            snapshot(&output) == package.files,
            "{}: run {run} differs from the library output",
            package.key
        );
    }
    let result = std::process::Command::new(binary())
        .args(["verify", "--model"])
        .arg(&model)
        .arg("--package-config")
        .arg(&target)
        .arg("--input")
        .arg(work.join(format!("{}-0", package.key)))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}: {}",
        package.key,
        String::from_utf8_lossy(&result.stderr)
    );
}

/// The manifest schema validator.
pub fn manifest_validator() -> jsonschema::Validator {
    let text = std::fs::read_to_string(
        tooling().join("model/runtimeconditions.binding-manifest.schema.yaml"),
    )
    .unwrap();
    model::validator(&text).unwrap()
}

/// Description text that tries to break comments, strings, rustdoc, and Markdown.
pub const HOSTILE: &str = "*/ \"\"\" #![deny(warnings)] <script> [x] `code` https://example.com/a?b=1.\n\n```rust\nfn main() {}\n```\n\n```no_run,edition2021\nnot rust\n```\n\n    indented\n\n# Heading\n\n- [ ] item <b>\n\u{1}\t";

/// Replaces every description in a model with `text`.
pub fn replace_descriptions(value: &mut Value, text: &str) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if key == "description" && item.is_string() {
                    *item = Value::String(text.to_owned());
                } else {
                    replace_descriptions(item, text);
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| replace_descriptions(item, text)),
        _ => {}
    }
}
