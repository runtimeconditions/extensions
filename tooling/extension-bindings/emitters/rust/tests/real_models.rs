//! The committed first-party models, emitted in dependency order with real
//! provider crates.

mod support;

#[test]
fn the_committed_first_party_models_emit_verify_and_compile() {
    let packages = support::real_packages();
    // New first-party packages appear here once their Go bindings are committed, so the
    // test checks for two it needs, a provider and a crate that depends on it, not a count.
    for key in ["common-integrations", "env-configuration"] {
        assert!(
            packages.iter().any(|package| package.key == key),
            "{key} is missing"
        );
    }
    let work = support::work_directory("real-models");
    for package in &packages {
        support::check_package(package, &work);
        support::check_command_line_emissions(package, &work);
    }
    support::workspace::check_crates("real-models-crates", &packages);
}
