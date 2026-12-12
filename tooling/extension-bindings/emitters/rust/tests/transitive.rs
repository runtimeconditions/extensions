//! A root crate reaches a transitive owner's declaration through its direct
//! dependency's re-export.

mod support;

use std::collections::BTreeMap;

use runtimeconditions_binding_emitter_rust::dependencies::dependency_model;
use runtimeconditions_binding_emitter_rust::diagnostics::Error;
use runtimeconditions_binding_emitter_rust::metadata::MANIFEST_PATH;
use runtimeconditions_binding_emitter_rust::plan;
use runtimeconditions_binding_emitter_rust::target::{Dependency, PackageTarget};

const CASE: &str = "03-transitive-closure";

#[test]
fn root_middle_and_leaf_compile_together_through_the_middle_crates_reexport() {
    let model = support::load_model(&support::model_path(CASE));
    let middle = support::direct_dependencies(&model)[0].clone();
    let leaf = model["vocabulary"]["importedDeclarations"][0]["owner"]
        .as_str()
        .unwrap()
        .to_owned();
    let packages = vec![
        support::package(
            "leaf",
            "rc-leaf",
            dependency_model(&model, &leaf).unwrap(),
            &BTreeMap::new(),
        ),
        support::package(
            "middle",
            "rc-middle",
            dependency_model(&model, &middle).unwrap(),
            &BTreeMap::from([(leaf, "rc-leaf".to_owned())]),
        ),
        support::package(
            "root",
            "rc-root",
            model,
            &BTreeMap::from([(middle, "rc-middle".to_owned())]),
        ),
    ];
    let work = support::work_directory("transitive");
    for package in &packages {
        support::check_package(package, &work);
    }
    let [leaf, middle, root] = &packages[..] else {
        unreachable!()
    };
    assert!(
        leaf.files["src/bindings.rs"]
            .contains("pub fn worker(fields: &[&dyn WorkerField]) -> Declaration {")
    );
    let middle_source = &middle.files["src/bindings.rs"];
    assert!(
        middle_source.contains("pub use rc_leaf::WorkerField;\npub use rc_leaf::worker;\n"),
        "{middle_source}"
    );
    // The middle extension declares the interface type `process` without a schema; it still gets a type.
    assert!(
        middle_source.contains("pub struct Process {}\n\nimpl WorkerField for Process {"),
        "{middle_source}"
    );
    let middle_manifest = &middle.files[MANIFEST_PATH];
    assert!(
        middle_manifest.contains("declarationCoordinate: kind:worker"),
        "{middle_manifest}"
    );
    let root_source = &root.files["src/bindings.rs"];
    assert!(
        root_source.contains("pub use rc_middle::WorkerField;\npub use rc_middle::worker;\n"),
        "{root_source}"
    );
    assert!(root.files["Cargo.toml"].ends_with("\n[dependencies]\nrc-middle = \"^1.0.0\"\n"));
    support::workspace::check_crates("transitive-crates", &packages);
}

#[test]
fn a_dependency_set_that_differs_from_the_model_is_rejected() {
    let model = support::load_model(&support::model_path(CASE));
    let mut target = support::target_for("root", "rc-root", &model, &BTreeMap::new());
    let code = |target: &PackageTarget| match plan::build(&model, target) {
        Err(Error::Diagnostic(diagnostic)) => diagnostic.code,
        other => panic!("expected a diagnostic, got {other:?}"),
    };
    target.dependencies.push(Dependency {
        extension: "https://example.com/unrelated:1.0.0".to_owned(),
        crate_name: "rc-unrelated".to_owned(),
        lib_name: "rc_unrelated".to_owned(),
        version: support::VERSION.to_owned(),
        version_range: None,
    });
    assert_eq!(code(&target), "RCR1009");
    target.dependencies.clear();
    assert_eq!(code(&target), "RCR1009");
}
