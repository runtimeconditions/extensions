//! Documentation: descriptions become doc comments and a README, prose is safe
//! for rustdoc, and documentation never changes the API.

mod support;

use runtimeconditions_binding_emitter_rust::source::{escape, prose_lines, rust_string};
use runtimeconditions_binding_emitter_rust::templates::toml_string;
use runtimeconditions_binding_emitter_rust::{plan, source, verification};

#[test]
fn prose_is_escaped_for_rustdoc() {
    assert_eq!(escape("a <b> [c]"), "a \\<b\\> \\[c\\]");
    assert_eq!(
        escape("see https://example.com/a."),
        "see <https://example.com/a>."
    );
    assert_eq!(
        escape("(https://example.com/a)"),
        "(<https://example.com/a>)"
    );
    assert_eq!(escape("`a<b>[c]`"), "`a<b>[c]`");
    assert_eq!(
        escape("[docs](https://example.com)"),
        "[docs](https://example.com)"
    );
}

#[test]
fn paragraphs_wrap_and_structured_blocks_keep_their_lines() {
    let text = "one two three four five six\n\n- a\n- b\n\n| x | y |\n| --- | --- |\n\n```\nlet x = 1;\n```\n\n```yaml\nk: v\n```";
    assert_eq!(
        prose_lines(text, 14),
        [
            "one two three",
            "four five six",
            "",
            "- a",
            "- b",
            "",
            "| x | y |",
            "| --- | --- |",
            "",
            "```text",
            "let x = 1;",
            "```",
            "",
            "```yaml",
            "k: v",
            "```",
        ]
    );
    for language in [
        "rust",
        "no_run",
        "rust,should_panic",
        "edition2021",
        "ignore",
    ] {
        assert_eq!(
            prose_lines(&format!("```{language}\nx\n```"), 80)[0],
            "```text",
            "{language}"
        );
    }
    assert_eq!(prose_lines("```sh\nx\n```", 80)[0], "```sh");
}

#[test]
fn literals_escape_their_content() {
    assert_eq!(rust_string("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u{1}\"");
    assert_eq!(toml_string("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
}

#[test]
fn documentation_never_changes_the_api() {
    let packages = support::conformance_packages();
    let work = support::work_directory("docs");
    for package in packages {
        let original = verification::expected_api(&package.plan);
        for text in ["", support::HOSTILE] {
            let mut model = package.model.clone();
            support::replace_descriptions(&mut model, text);
            let changed = plan::build(&model, &package.plan.target).unwrap();
            assert_eq!(
                verification::expected_api(&changed),
                original,
                "{}",
                package.key
            );
            let files = source::render_package(&changed, &model).unwrap();
            for (path, content) in &files {
                support::check_text(
                    path,
                    content,
                    runtimeconditions_binding_emitter_rust::model::digest(&model),
                );
            }
            let output = work.join(format!("{}-{}", package.key, text.len()));
            support::write_tree(&output, &files);
            assert_eq!(
                verification::api_surface(&output).unwrap(),
                original,
                "{}",
                package.key
            );
        }
    }
}

fn mode_shape(properties: &mut serde_json::Value) -> &mut serde_json::Value {
    let item = properties
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["name"] == "mode")
        .unwrap();
    &mut item["shape"]
}

#[test]
fn an_open_string_field_lists_its_known_values() {
    let case = "10-scoped-domains-collisions";
    let mut model = support::load_model(&support::model_path(case));
    // The schema no longer closes `mode`, but the vocabulary still lists `streaming`.
    for path in ["schemas", "scopes"] {
        mode_shape(&mut model[path][0]["projection"]["properties"])
            .as_object_mut()
            .unwrap()
            .remove("values");
    }
    let package = support::package("open-values", "rc-open-values", model, &Default::default());
    let bindings = &package.files["src/bindings.rs"];
    let expected = "pub struct GrpcMode {\n    /// Known values: `streaming`. Other values are allowed.\n    pub value: String,\n}";
    assert!(bindings.contains(expected), "{bindings}");
    assert!(!bindings.contains("GrpcModeValue"));
}

fn documented(case: &str) -> support::Package {
    support::conformance_packages()
        .into_iter()
        .find(|package| package.crate_name == support::conformance_crate(case))
        .unwrap()
}

fn assert_contains(text: &str, expected: &str) {
    assert!(
        text.contains(expected),
        "missing:\n{expected}\n\nin:\n{text}"
    );
}

#[test]
fn extension_descriptions_become_doc_comments_and_a_readme() {
    let package = documented("14-documented-extension");
    let header = format!(
        "// {}",
        runtimeconditions_binding_emitter_rust::metadata::header(&package.model)
    );
    assert_eq!(
        package.files["src/lib.rs"],
        format!(
            "{header}\n\n//! Common integrations a workload depends on: network APIs (HTTP and SMTP), databases (relational\n//! and document) and key/value caches. Start here when a workload needs one of these, and use more\n//! specific extensions when they exist.\n//!\n//! Runtime Conditions extension:\n//! <https://runtimeconditions.io/conformance/documented-extension:1.0.0>\n\nmod bindings;\n\npub use bindings::*;\n"
        )
    );
    // A ```condition example becomes a Rust example that calls the declaration.
    assert_contains(
        &package.files["src/bindings.rs"],
        "/// Declares a Condition of kind `cache`.\n///\n/// The workload keeps frequently used data in a cache for fast access.\n///\n/// Example: a workload that needs Redis.\n///\n/// ```rust\n/// use rc_conformance_documented_extension::{KeyValue, KeyValueEngine, cache};\n///\n/// cache(&[&KeyValue { engine: Some(KeyValueEngine::Redis) }]);\n/// ```\n",
    );
    let readme = &package.files["README.md"];
    for expected in [
        "# rc-conformance-documented-extension\n\nCommon integrations a workload depends on:",
        "```toml\n[dependencies]\nrc-conformance-documented-extension = \"1.0.0\"\n```\n\nRuntime Conditions extension: https://runtimeconditions.io/conformance/documented-extension:1.0.0\n\n## Conditions\n",
        "<details>\n<summary><b>api</b> · <code>http</code>: The API is reached over HTTP.</summary>\n\n`Http` is the `interface` of an `api` Condition.\n",
        "## cache\n\n`cache` declares a `cache` Condition.\n",
        "```rust\nuse rc_conformance_documented_extension::{KeyValue, KeyValueEngine, cache};\n\ncache(&[&KeyValue { engine: Some(KeyValueEngine::Redis) }]);\n```\n\nIn a Profile, this declares:\n\n```yaml\nkind: cache\n",
        "\nEvery struct, field and enum variant is documented in the crate documentation.\n",
    ] {
        assert_contains(readme, expected);
    }
    // An example for a dependency's kind calls the dependency's declaration with types of both crates.
    let dependent = documented("15-documented-dependent");
    assert_contains(
        &dependent.files["README.md"],
        "```rust\nuse rc_conformance_documented_dependent::{\n    KeyValueConfiguration, KeyValueConfigurationEnv, KeyValueConfigurationEnvItem,\n};\nuse rc_conformance_documented_extension::{KeyValue, KeyValueEngine, cache};\n\ncache(&[\n    &KeyValue { engine: Some(KeyValueEngine::Redis) },\n",
    );
    // An undocumented extension has no README and a fixed crates.io description.
    let plain = documented("01-owned-kind-interface");
    assert!(!plain.files.contains_key("README.md"));
    assert_contains(
        &plain.files["Cargo.toml"],
        "\ndescription = \"Runtime Conditions Rust bindings: rc-conformance-owned-kind-interface\"\n",
    );
}

/// A crate whose descriptions try to break comments, rustdoc, and Markdown
/// still passes clippy, rustfmt, rustdoc with `-D warnings`, and its doc tests.
#[test]
fn hostile_descriptions_compile_and_pass_rustdoc() {
    let mut hostile = support::load_model(&support::model_path("14-documented-extension"));
    support::replace_descriptions(&mut hostile, support::HOSTILE);
    let package = support::package(
        "hostile-docs",
        "rc-hostile-docs",
        hostile,
        &Default::default(),
    );
    support::check_package(&package, &support::work_directory("hostile-docs"));
    support::workspace::check_crates("hostile-docs-crates", &[package]);
}
