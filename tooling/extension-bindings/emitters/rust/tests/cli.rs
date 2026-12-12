//! The command line: emit, verify, and api, and how they fail.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Setup {
    _directory: tempfile::TempDir,
    root: PathBuf,
    model: PathBuf,
    target: PathBuf,
}

fn setup() -> Setup {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().to_path_buf();
    let target = root.join("target.yaml");
    std::fs::write(&target, support::target_yaml(&support::base_target())).unwrap();
    Setup {
        _directory: directory,
        root,
        model: support::model_path("01-owned-kind-interface"),
        target,
    }
}

fn run(arguments: &[&str]) -> Output {
    Command::new(support::binary())
        .args(arguments)
        .output()
        .unwrap()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn emit(setup: &Setup, output: &Path) -> Output {
    run(&[
        "emit",
        "--model",
        text(&setup.model),
        "--package-config",
        text(&setup.target),
        "--output",
        text(output),
    ])
}

fn verify(setup: &Setup, input: &Path) -> Output {
    run(&[
        "verify",
        "--model",
        text(&setup.model),
        "--package-config",
        text(&setup.target),
        "--input",
        text(input),
    ])
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn emit_verify_and_api_work_end_to_end() {
    let setup = setup();
    let output = setup.root.join("out");
    let result = emit(&setup, &output);
    assert!(result.status.success(), "{}", stderr(&result));
    let printed: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(printed["output"], text(&output));
    let result = verify(&setup, &output);
    assert!(result.status.success(), "{}", stderr(&result));
    let verified: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(verified["modelMapping"], true);
    let result = run(&["api", "--input", text(&output)]);
    assert!(result.status.success(), "{}", stderr(&result));
    let api: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(api["api"], verified["api"]);
    assert!(
        api["api"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().starts_with("fn|service|"))
    );
    let result = run(&["--version"]);
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        format!("{}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn emit_refuses_an_occupied_output_and_writes_nothing() {
    let setup = setup();
    let output = setup.root.join("occupied");
    std::fs::create_dir_all(&output).unwrap();
    std::fs::write(output.join("keep.txt"), "keep").unwrap();
    let result = emit(&setup, &output);
    assert!(!result.status.success());
    assert!(stderr(&result).contains("RCR3001"), "{}", stderr(&result));
    assert_eq!(std::fs::read_dir(&output).unwrap().count(), 1);
    let file = setup.root.join("file");
    std::fs::write(&file, "x").unwrap();
    assert!(stderr(&emit(&setup, &file)).contains("RCR3001"));
    #[cfg(unix)]
    {
        let link = setup.root.join("link");
        std::os::unix::fs::symlink(setup.root.join("missing"), &link).unwrap();
        assert!(stderr(&emit(&setup, &link)).contains("RCR3001"));
    }
}

#[test]
fn emit_requires_the_emitter_digest() {
    let setup = setup();
    let base = std::fs::read_to_string(&setup.target).unwrap();
    let without: String = base
        .lines()
        .filter(|line| !line.starts_with("emitterSha256"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&setup.target, without).unwrap();
    let result = emit(&setup, &setup.root.join("out"));
    assert!(!result.status.success());
    assert!(
        stderr(&result).contains("RCR1006") && stderr(&result).contains("emitterSha256"),
        "{}",
        stderr(&result)
    );
    assert!(!setup.root.join("out").exists());
}

#[test]
fn bad_usage_and_mismatched_targets_fail() {
    let setup = setup();
    let output = setup.root.join("out");
    let model = text(&setup.model);
    let target = text(&setup.target);
    let out = text(&output);
    for arguments in [
        vec![],
        vec!["build"],
        vec!["emit", "--model", model],
        vec!["emit", "--model", model, "--package-config", target],
        vec![
            "emit",
            "--model",
            model,
            "--model",
            model,
            "--package-config",
            target,
            "--output",
            out,
        ],
        vec![
            "emit",
            "--model",
            model,
            "--package-config",
            target,
            "--input",
            out,
        ],
        vec![
            "emit",
            "--model",
            model,
            "--package-config",
            target,
            "--output",
            out,
            "--input",
            out,
        ],
        vec!["api", "--input", out, "--model", model],
        vec![
            "emit",
            "--model",
            model,
            "--package-config",
            target,
            "--output",
            out,
            "--extra",
            "x",
        ],
        vec!["--version", "x"],
    ] {
        let result = run(&arguments);
        assert_eq!(result.status.code(), Some(1), "{arguments:?}");
        assert!(
            stderr(&result).contains("usage:"),
            "{arguments:?}: {}",
            stderr(&result)
        );
    }
    let other = std::fs::read_to_string(&setup.target)
        .unwrap()
        .replace("owned-kind-interface:1.0.0", "other:1.0.0");
    std::fs::write(&setup.target, other).unwrap();
    let result = emit(&setup, &output);
    assert!(!result.status.success());
    assert!(!output.exists());
}

#[test]
fn verify_rejects_changed_packages() {
    let setup = setup();
    let original = setup.root.join("original");
    assert!(emit(&setup, &original).status.success());
    let changes: &[(&str, &str, &str, &str)] = &[
        (
            "src/bindings.rs",
            "pub endpoint: String,",
            "pub endpoint: Option<String>,",
            "native API or conformance mismatch",
        ),
        (
            "src/bindings.rs",
            "fn rc_marker_df708e288bc034b7(&self) {}",
            "fn rc_marker_0000000000000000(&self) {}",
            "mismatch",
        ),
        (
            "runtimeconditions/runtimeconditions.bindings.yaml",
            "markerInterface: ServiceField",
            "markerInterface: Other",
            "manifest",
        ),
        (
            "Cargo.toml",
            "version = \"1.0.0\"",
            "version = \"1.0.1\"",
            "Cargo.toml",
        ),
        // A private field stops other crates from writing a struct literal.
        (
            "src/bindings.rs",
            "pub endpoint: String,",
            "pub endpoint: String,\n    hidden: u8,",
            "unexpected private-field|Http|hidden|u8",
        ),
        // Doc comments must not hide other public items.
        (
            "src/bindings.rs",
            "#[derive(Clone, Debug, PartialEq)]\npub struct Http {",
            "/// Extra.\npub const EXTRA: u8 = 1;\n\n/// Extra.\npub type Extra = u8;\n\n#[derive(Clone, Debug, PartialEq)]\npub struct Http {",
            "unexpected other|pub const EXTRA: u8=1;",
        ),
        (
            "src/bindings.rs",
            "#[derive(Clone, Debug, PartialEq)]\npub struct Http {",
            "/// Extra.\npub mod extra {}\n\n#[macro_export]\nmacro_rules! extra {\n    () => {};\n}\n\n#[derive(Clone, Debug, PartialEq)]\npub struct Http {",
            "unexpected other|",
        ),
    ];
    for (index, (path, from, to, message)) in changes.iter().enumerate() {
        let copy = setup.root.join(format!("copy-{index}"));
        support::write_tree(&copy, &support::snapshot(&original));
        let file = copy.join(path);
        let content = std::fs::read_to_string(&file).unwrap();
        assert!(content.contains(from), "{path}: {from}");
        std::fs::write(&file, content.replacen(from, to, 1)).unwrap();
        let result = verify(&setup, &copy);
        assert!(!result.status.success(), "{path}");
        assert!(
            stderr(&result).contains(message),
            "{path}: {}",
            stderr(&result)
        );
    }
    let extra = setup.root.join("extra");
    support::write_tree(&extra, &support::snapshot(&original));
    std::fs::write(extra.join("src/more.rs"), "pub fn more() {}\n").unwrap();
    assert!(stderr(&verify(&setup, &extra)).contains("unexpected file src/more.rs"));
    let missing = setup.root.join("missing");
    support::write_tree(&missing, &support::snapshot(&original));
    std::fs::remove_file(missing.join("src/lib.rs")).unwrap();
    assert!(stderr(&verify(&setup, &missing)).contains("src/lib.rs is missing"));
    // Documentation changes do not change the API.
    let documented = setup.root.join("documented");
    support::write_tree(&documented, &support::snapshot(&original));
    let file = documented.join("src/bindings.rs");
    let content = std::fs::read_to_string(&file)
        .unwrap()
        .replace("pub struct Http {", "/// Extra text.\npub struct Http {");
    std::fs::write(&file, content).unwrap();
    let result = verify(&setup, &documented);
    assert!(result.status.success(), "{}", stderr(&result));
}
