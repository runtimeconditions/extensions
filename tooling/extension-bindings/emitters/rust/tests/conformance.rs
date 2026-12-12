//! The conformance cases: each one emits, verifies, and compiles, and three
//! independent emissions are byte-identical.

mod support;

use support::Package;
use support::workspace::{self, Workspace};

fn conformance_package<'a>(packages: &'a [Package], case: &str) -> &'a Package {
    packages
        .iter()
        .find(|package| package.crate_name == support::conformance_crate(case))
        .unwrap()
}

#[test]
fn conformance_cases_emit_verify_and_compile() {
    let packages = support::conformance_packages();
    assert_eq!(packages.len(), 12);
    let work = support::work_directory("conformance");
    for package in &packages {
        support::check_package(package, &work);
    }
    workspace::check_crates("conformance-crates", &packages);
}

#[test]
fn three_independent_emissions_are_byte_identical() {
    let work = support::work_directory("conformance-emissions");
    for package in support::conformance_packages() {
        support::check_command_line_emissions(&package, &work);
    }
}

#[test]
fn the_emitter_output_contains_exactly_the_declared_package_files() {
    let packages = support::conformance_packages();
    let files = |case: &str| -> Vec<String> {
        conformance_package(&packages, case)
            .files
            .keys()
            .cloned()
            .collect()
    };
    let mut expected = vec![
        "Cargo.toml",
        "runtimeconditions/runtimeconditions.bindings.yaml",
        "src/bindings.rs",
        "src/lib.rs",
    ];
    assert_eq!(files("01-owned-kind-interface"), expected);
    // Only a documented root extension gets a README.
    expected.insert(1, "README.md");
    assert_eq!(files("14-documented-extension"), expected);
}

struct Probe {
    name: &'static str,
    case: &'static str,
    good: &'static str,
    bad: &'static str,
    code: &'static str,
}

const PROBES: &[Probe] = &[
    Probe {
        name: "wrong-enum-value",
        case: "10-scoped-domains-collisions",
        good: "let _ = HttpModeValue::Proxy;",
        bad: "let _ = HttpModeValue::Tunnel;",
        code: "E0599",
    },
    Probe {
        name: "wrong-scalar-type",
        case: "01-owned-kind-interface",
        good: "let _ = Http { endpoint: \"https://example.com\".to_owned() };",
        bad: "let _ = Http { endpoint: 1 };",
        code: "E0308",
    },
    Probe {
        name: "missing-required-field",
        case: "01-owned-kind-interface",
        good: "let _ = Region { value: \"eu\".to_owned() };",
        bad: "let _ = Region {};",
        code: "E0063",
    },
    Probe {
        name: "value-that-is-not-a-field",
        case: "01-owned-kind-interface",
        good: "let _ = service(&[&Region { value: \"eu\".to_owned() }]);",
        bad: "let _ = service(&[&\"eu\".to_owned()]);",
        code: "E0277",
    },
    Probe {
        name: "field-of-another-kind",
        case: "14-documented-extension",
        good: "let _ = datastore(&[&Relational { engine: None }]);",
        bad: "let _ = cache(&[&Relational { engine: None }]);",
        code: "E0277",
    },
];

fn check(workspace: &Workspace, crate_name: &str) -> (bool, String) {
    let output = workspace
        .cargo(None, &["check", "--offline", "-p", crate_name])
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Code that misuses a generated crate must not compile, with the expected
/// rustc error. Each probe also has a correct version that must compile, so a
/// failure comes from the misuse and not the setup.
#[test]
fn generated_types_reject_values_the_model_does_not_allow() {
    let packages = support::conformance_packages();
    let generated: Vec<String> = packages
        .iter()
        .map(|package| package.crate_name.clone())
        .collect();
    let mut workspace = Workspace::new("probes");
    let mut cases: Vec<&str> = PROBES.iter().map(|probe| probe.case).collect();
    cases.sort();
    cases.dedup();
    for case in cases {
        let package = conformance_package(&packages, case);
        workspace.add_package(&package.crate_name, &package.files);
        for stub in workspace::stubs(&package.plan, &generated, false) {
            workspace.add_package(&stub.crate_name, &stub.files);
        }
    }
    for probe in PROBES {
        let package = conformance_package(&packages, probe.case);
        for (prefix, body) in [("good", probe.good), ("bad", probe.bad)] {
            workspace.add_test_crate(
                &format!("{prefix}-{}", probe.name),
                std::slice::from_ref(&package.crate_name),
                &format!(
                    "//! A probe.\n\nuse {}::*;\n\n/// Uses the crate.\npub fn probe() {{\n    {body}\n}}\n",
                    package.lib_name
                ),
            );
        }
    }
    workspace.finish();
    for probe in PROBES {
        let (ok, stderr) = check(&workspace, &format!("good-{}", probe.name));
        assert!(
            ok,
            "{}: the correct version must compile:\n{stderr}",
            probe.name
        );
        let (ok, stderr) = check(&workspace, &format!("bad-{}", probe.name));
        assert!(!ok, "{}: the misuse must not compile", probe.name);
        assert!(
            stderr.contains(&format!("error[{}]", probe.code)),
            "{}: expected {}:\n{stderr}",
            probe.name,
            probe.code
        );
    }
}

/// A provider whose marker method differs from the one the dependent crate
/// implements makes the additive case fail to compile.
#[test]
fn an_additive_field_type_is_checked_against_the_providers_marker() {
    let packages = support::conformance_packages();
    let generated: Vec<String> = packages
        .iter()
        .map(|package| package.crate_name.clone())
        .collect();
    let package = conformance_package(&packages, "02-additive-field");
    for wrong in [false, true] {
        let mut workspace = Workspace::new(if wrong {
            "marker-wrong"
        } else {
            "marker-right"
        });
        workspace.add_package(&package.crate_name, &package.files);
        let stubs = workspace::stubs(&package.plan, &generated, wrong);
        assert_eq!(stubs.len(), 1);
        if wrong {
            assert!(stubs[0].files["src/lib.rs"].contains(workspace::WRONG_MARKER));
        }
        workspace.add_package(&stubs[0].crate_name, &stubs[0].files);
        workspace.finish();
        let (ok, stderr) = check(&workspace, &package.crate_name);
        if wrong {
            assert!(
                !ok,
                "the additive crate must not compile against a provider with another marker method"
            );
            assert!(
                stderr.contains("error[E0407]") && stderr.contains("error[E0046]"),
                "{stderr}"
            );
        } else {
            assert!(ok, "{stderr}");
        }
    }
}
