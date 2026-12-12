//! A temporary Cargo workspace for generated crates, built offline, with
//! provider stubs, exercise crates, and README example crates, and the checks
//! that run on it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::{Command, Output};

use runtimeconditions_binding_emitter_rust::plan::EmissionPlan;

use super::{Package, exercise};

/// A workspace under `target/rc-tests/<name>`.
pub struct Workspace {
    pub root: PathBuf,
    members: Vec<String>,
    patches: Vec<String>,
}

impl Workspace {
    pub fn new(name: &str) -> Self {
        Workspace {
            root: super::work_directory(name),
            members: Vec::new(),
            patches: Vec::new(),
        }
    }

    pub fn crate_directory(&self, name: &str) -> PathBuf {
        self.root.join("crates").join(name)
    }

    /// Adds a crate that other crates depend on by registry name.
    pub fn add_package(&mut self, name: &str, files: &BTreeMap<String, String>) {
        super::write_tree(&self.crate_directory(name), files);
        self.members.push(name.to_owned());
        self.patches.push(name.to_owned());
    }

    /// Adds a test crate with path dependencies on workspace crates.
    pub fn add_test_crate(&mut self, name: &str, dependencies: &[String], source: &str) {
        let mut manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\nrust-version = \"1.85\"\npublish = false\n\n[dependencies]\n"
        );
        for dependency in dependencies {
            manifest.push_str(&format!(
                "{dependency} = {{ path = \"../{dependency}\" }}\n"
            ));
        }
        let mut files = BTreeMap::new();
        files.insert("Cargo.toml".to_owned(), manifest);
        files.insert("src/lib.rs".to_owned(), source.to_owned());
        super::write_tree(&self.crate_directory(name), &files);
        self.members.push(name.to_owned());
    }

    /// Writes the workspace manifest.
    pub fn finish(&self) {
        let mut text = String::from("[workspace]\nresolver = \"3\"\nmembers = [\n");
        for member in &self.members {
            text.push_str(&format!("    \"crates/{member}\",\n"));
        }
        text.push_str("]\n\n[patch.crates-io]\n");
        for name in &self.patches {
            text.push_str(&format!("{name} = {{ path = \"crates/{name}\" }}\n"));
        }
        std::fs::write(self.root.join("Cargo.toml"), text).unwrap();
    }

    /// A `cargo` command in the workspace, with the given toolchain when set.
    pub fn cargo(&self, toolchain: Option<&str>, arguments: &[&str]) -> Command {
        let mut command = Command::new("cargo");
        if let Some(toolchain) = toolchain {
            command.arg(format!("+{toolchain}"));
        }
        command
            .args(arguments)
            .current_dir(&self.root)
            .env("CARGO_TARGET_DIR", self.root.join("target"));
        for name in [
            "RUSTFLAGS",
            "RUSTDOCFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
        ] {
            command.env_remove(name);
        }
        command
    }

    /// Runs a command and panics with its output when it fails.
    pub fn run(&self, mut command: Command) -> Output {
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{command:?} failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    /// The `src/lib.rs` files of crates added with [`Workspace::add_package`].
    pub fn package_roots(&self, names: &[String]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| self.crate_directory(name).join("src/lib.rs"))
            .collect()
    }
}

/// The marker method a broken stub uses, so the dependent crate cannot compile.
pub const WRONG_MARKER: &str = "rc_marker_0000000000000000";

/// One stub crate: its name and files.
pub struct Stub {
    pub crate_name: String,
    pub files: BTreeMap<String, String>,
}

/// The provider stub crates a plan needs: one per provider that is not a generated crate.
/// With `wrong_marker`, every marker method is replaced by [`WRONG_MARKER`].
pub fn stubs(plan: &EmissionPlan, generated: &[String], wrong_marker: bool) -> Vec<Stub> {
    // crate name -> protocol -> (function, method)
    let mut providers: BTreeMap<String, BTreeMap<String, (Option<String>, String)>> =
        BTreeMap::new();
    for item in &plan.target.dependencies {
        providers.entry(item.crate_name.clone()).or_default();
    }
    for item in &plan.imported {
        let protocols = providers
            .entry(item.provider.crate_name.clone())
            .or_default();
        protocols.insert(
            item.protocol.clone(),
            (Some(item.function.clone()), item.method.clone()),
        );
    }
    for item in &plan.types {
        if let Some(marker) = &item.marker
            && let Some(provider) = &marker.provider
        {
            let protocols = providers.entry(provider.crate_name.clone()).or_default();
            protocols
                .entry(marker.protocol.clone())
                .or_insert((None, marker.method.clone()));
        }
    }
    providers
        .into_iter()
        .filter(|(name, _)| !generated.contains(name))
        .map(|(crate_name, protocols)| {
            let mut source = String::from("//! A provider stub for tests.\n\n");
            source.push_str("/// The value a declaration function returns.\n");
            source.push_str("#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct Declaration(());\n");
            for (protocol, (function, method)) in protocols {
                let method = if wrong_marker { WRONG_MARKER.to_owned() } else { method };
                source.push_str(&format!(
                    "\n/// A marker trait.\npub trait {protocol} {{\n    #[doc(hidden)]\n    fn {method}(&self);\n}}\n"
                ));
                let function = function.unwrap_or_else(|| format!("declare_{}", protocol.to_lowercase()));
                source.push_str(&format!(
                    "\n/// A declaration function.\npub fn {function}(fields: &[&dyn {protocol}]) -> Declaration {{\n    let _ = fields;\n    Declaration(())\n}}\n"
                ));
            }
            let lib_name = crate_name.replace('-', "_");
            let manifest = format!(
                "[package]\nname = \"{crate_name}\"\nversion = \"{}\"\nedition = \"2024\"\nrust-version = \"1.85\"\npublish = false\n\n[lib]\nname = \"{lib_name}\"\npath = \"src/lib.rs\"\n",
                super::VERSION
            );
            let mut files = BTreeMap::new();
            files.insert("Cargo.toml".to_owned(), manifest);
            files.insert("src/lib.rs".to_owned(), source);
            Stub { crate_name, files }
        })
        .collect()
}

/// The generated ```` ```rust ```` examples of a README: blocks that start
/// with `use`. Code blocks copied from descriptions are not examples.
fn readme_examples(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current: Option<Vec<&str>> = None;
    for line in text.lines() {
        match current.as_mut() {
            None if line == "```rust" => current = Some(Vec::new()),
            None => {}
            Some(lines) if line == "```" => {
                if lines.first().is_some_and(|first| first.starts_with("use ")) {
                    result.push(lines.join("\n"));
                }
                current = None;
            }
            Some(lines) => lines.push(line),
        }
    }
    result
}

fn readme_source(examples: &[String]) -> String {
    let mut text = String::from("//! The README examples of the crate under test.\n");
    for (index, example) in examples.iter().enumerate() {
        text.push_str(&format!("\n#[test]\nfn example_{index}() {{\n"));
        for line in example.lines() {
            text.push_str(&format!("    {line}\n"));
        }
        text.push_str("}\n");
    }
    text
}

/// Builds the packages in one offline workspace with their stub providers, an
/// exercise crate each, and their README examples, then runs `cargo build`,
/// `cargo clippy -D warnings`, `rustfmt --check`, `cargo doc` with
/// `-D warnings`, and `cargo test` (doc tests, exercise crates, and README
/// examples). With `RC_RUST_MSRV_TOOLCHAIN` set, also runs `cargo check` with
/// that toolchain.
pub fn check_crates(name: &str, packages: &[Package]) {
    let mut workspace = Workspace::new(name);
    let generated: Vec<String> = packages
        .iter()
        .map(|package| package.crate_name.clone())
        .collect();
    let mut stubs_added: BTreeSet<String> = BTreeSet::new();
    for package in packages {
        workspace.add_package(&package.crate_name, &package.files);
        for stub in stubs(&package.plan, &generated, false) {
            if stubs_added.insert(stub.crate_name.clone()) {
                workspace.add_package(&stub.crate_name, &stub.files);
            }
        }
        workspace.add_test_crate(
            &format!("{}-exercise", package.crate_name),
            std::slice::from_ref(&package.crate_name),
            &exercise::source(&package.plan),
        );
        let examples = package
            .files
            .get("README.md")
            .map(|readme| readme_examples(readme))
            .unwrap_or_default();
        if !examples.is_empty() {
            let mut dependencies = vec![package.crate_name.clone()];
            dependencies.extend(
                package
                    .plan
                    .target
                    .dependencies
                    .iter()
                    .map(|item| item.crate_name.clone()),
            );
            workspace.add_test_crate(
                &format!("{}-readme", package.crate_name),
                &dependencies,
                &readme_source(&examples),
            );
        }
    }
    workspace.finish();

    workspace.run(workspace.cargo(None, &["build", "--offline", "--workspace"]));
    workspace.run(workspace.cargo(
        None,
        &[
            "clippy",
            "--offline",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    ));
    let mut rustfmt = Command::new("rustfmt");
    rustfmt.args([
        "--check",
        "--edition",
        "2024",
        "--config",
        "style_edition=2024",
    ]);
    rustfmt.args(workspace.package_roots(&generated));
    rustfmt.current_dir(&workspace.root);
    workspace.run(rustfmt);
    let mut doc = workspace.cargo(None, &["doc", "--offline", "--workspace", "--no-deps"]);
    doc.env("RUSTDOCFLAGS", "-D warnings");
    workspace.run(doc);
    workspace.run(workspace.cargo(None, &["test", "--offline", "--workspace"]));

    if let Ok(toolchain) = std::env::var("RC_RUST_MSRV_TOOLCHAIN")
        && !toolchain.is_empty()
    {
        let version = workspace.run(workspace.cargo(Some(&toolchain), &["--version"]));
        let version = String::from_utf8_lossy(&version.stdout).into_owned();
        assert!(
            version.starts_with(&format!("cargo {toolchain}")),
            "unexpected toolchain: {version}"
        );
        workspace.run(workspace.cargo(
            Some(&toolchain),
            &["check", "--offline", "--workspace", "--all-targets"],
        ));
    }
}
