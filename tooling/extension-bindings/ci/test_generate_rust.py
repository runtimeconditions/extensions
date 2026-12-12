"""Exercise the Rust generation script."""

from __future__ import annotations

import hashlib
import json
import sys
import textwrap
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

import yaml
from generation import describe, select_targets
from testsupport import CI, RepoTestCase, load_script, run_script

try:
    import jsonschema
except ImportError:  # The generation workflows install only PyYAML.
    jsonschema = None

script = load_script("generate-rust.py")
MODEL = CI.parent / "model"

ROOT_EXTENSION = "https://example.test/owner/v1/extension.yaml"
ADDON_EXTENSION = "https://example.test/addon/v1/extension.yaml"


def rust(key: str, version: str = "0.1.0") -> dict:
    return {
        "coordinate": f"runtimeconditions-{key}",
        "name": f"runtimeconditions_{key.replace('-', '_')}",
        "version": version,
        "sourceDirectory": f"bindings/{key}/rust",
        "languageVersion": "1.100.1",
        "publicationMode": "registry",
        "registryId": "crates-io",
    }


class RustGenerationTests(RepoTestCase):
    def setUp(self) -> None:
        super().setUp()
        self.packages["owner"]["languages"]["rust"] = rust("owner")
        self.packages["owner"]["rootExtension"] = ROOT_EXTENSION
        self.packages["addon"]["languages"]["rust"] = rust("addon")
        self.packages["addon"]["rootExtension"] = ADDON_EXTENSION
        self.write_catalog()
        self.catalog_document = {
            "repositoryUrl": "https://github.com/example/extensions",
            "packages": self.packages,
        }

    def test_configure_reports_the_rust_version_and_whether_rust_is_selected(self) -> None:
        output = self.root.parent / "github-output"
        for targets, version, has_rust in [
            ("owner:rust", "1.100.1", "true"),
            ("owner:go", "", "false"),
            ("owner:go,owner:rust", "1.100.1", "true"),
        ]:
            with self.subTest(targets=targets):
                values = run_script(
                    "generate-rust.py",
                    self.root,
                    output,
                    "configure",
                    "--targets",
                    targets,
                )
                self.assertEqual(values, {"rust-version": version, "has-rust": has_rust})

    def test_the_emitter_digest_follows_its_sources_and_not_its_build(self) -> None:
        emitter = self.root / "emitter"
        for name, data in {
            "Cargo.toml": "[package]\n",
            "Cargo.lock": "version = 4\n",
            "rust-toolchain.toml": "[toolchain]\n",
            "package-target.schema.yaml": "type: object\n",
            "src/main.rs": "fn main() {}\n",
            "src/plan/mod.rs": "pub struct Plan;\n",
            "templates/Cargo.toml.tmpl": "[package]\n",
        }.items():
            path = emitter / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(data, encoding="utf-8")
        first = script.emitter_digest(emitter)
        for name in (
            "target/release/runtimeconditions-binding-emitter-rust",
            "tests/contract.rs",
            "testdata/package-target.yaml",
            "CONTRACT.md",
        ):
            path = emitter / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("not an input\n", encoding="utf-8")
        self.assertEqual(script.emitter_digest(emitter), first)
        for name in ("Cargo.lock", "rust-toolchain.toml", "src/plan/mod.rs", "templates/Cargo.toml.tmpl"):
            with self.subTest(name=name):
                path = emitter / name
                original = path.read_text(encoding="utf-8")
                path.write_text(original + "// changed\n", encoding="utf-8")
                self.assertNotEqual(script.emitter_digest(emitter), first)
                path.write_text(original, encoding="utf-8")
        self.assertEqual(script.emitter_digest(emitter), first)

    def test_the_package_manifest_lists_every_file_but_itself_in_the_go_format(self) -> None:
        package = self.root / "package"
        (package / "runtimeconditions").mkdir(parents=True)
        (package / "runtimeconditions" / script.FILE_MANIFEST).write_text("inner\n", encoding="utf-8")
        (package / "Cargo.toml").write_text("a\n", encoding="utf-8")
        (package / script.FILE_MANIFEST).write_text("stale\n", encoding="utf-8")
        digest = lambda text: hashlib.sha256(text.encode()).hexdigest()
        self.assertEqual(
            script.file_manifest(package),
            "apiVersion: runtimeconditions.io/file-manifest/v1alpha1\n"
            "kind: RuntimeConditionsFileManifest\n"
            "files:\n"
            f"    Cargo.toml: {digest('a' + chr(10))}\n"
            f"    runtimeconditions/{script.FILE_MANIFEST}: {digest('inner' + chr(10))}\n",
        )

    def test_the_resource_manifest_lists_the_resources_relative_to_their_directory(self) -> None:
        resources = self.root / "resources"
        resources.mkdir()
        (resources / script.MODEL_FILE).write_text("model\n", encoding="utf-8")
        (resources / script.EXTENSION_FILE).write_text("extension\n", encoding="utf-8")
        (resources / script.FILE_MANIFEST).write_text("stale\n", encoding="utf-8")
        digest = lambda text: hashlib.sha256(text.encode()).hexdigest()
        self.assertEqual(
            script.resource_manifest(resources),
            "apiVersion: runtimeconditions.io/file-manifest/v1alpha1\n"
            "kind: RuntimeConditionsFileManifest\n"
            "files:\n"
            f"    {script.MODEL_FILE}: {digest('model' + chr(10))}\n"
            f"    {script.EXTENSION_FILE}: {digest('extension' + chr(10))}\n",
        )

    def test_the_package_target_comes_from_the_catalog_and_the_model(self) -> None:
        model = {"dependencyEdges": [{"from": ROOT_EXTENSION, "to": ADDON_EXTENSION}]}
        target = script.package_target(self.catalog_document, "owner", model, "f" * 64)
        self.assertEqual(target["apiVersion"], "runtimeconditions.io/rust-package-target/v1alpha1")
        self.assertEqual(target["kind"], "RuntimeConditionsRustPackageTarget")
        self.assertEqual(target["packageKey"], "owner")
        self.assertEqual(target["rootExtension"], ROOT_EXTENSION)
        self.assertEqual(target["crateName"], "runtimeconditions-owner")
        self.assertEqual(target["libName"], "runtimeconditions_owner")
        self.assertEqual(target["version"], "0.1.0")
        self.assertEqual(target["sourceDirectory"], "bindings/owner/rust")
        self.assertEqual(target["minimumRustVersion"], "1.85")
        self.assertEqual(target["publicationMode"], "registry")
        self.assertEqual(target["registryId"], "crates-io")
        self.assertEqual(target["repositoryUrl"], "https://github.com/example/extensions")
        self.assertEqual(target["emitterSha256"], "f" * 64)
        self.assertEqual(
            target["dependencies"],
            [
                {
                    "extension": ADDON_EXTENSION,
                    "crateName": "runtimeconditions-addon",
                    "libName": "runtimeconditions_addon",
                    "version": "0.1.0",
                }
            ],
        )

    def test_a_package_without_dependency_edges_has_no_dependencies(self) -> None:
        target = script.package_target(self.catalog_document, "addon", {}, "f" * 64)
        self.assertEqual(target["dependencies"], [])

    def test_only_the_root_extensions_own_edges_become_dependencies(self) -> None:
        model = {
            "dependencyEdges": [
                {"from": ROOT_EXTENSION, "to": ADDON_EXTENSION},
                {"from": ADDON_EXTENSION, "to": "https://example.test/base/v1/extension.yaml"},
            ]
        }
        target = script.package_target(self.catalog_document, "owner", model, "f" * 64)
        self.assertEqual([item["extension"] for item in target["dependencies"]], [ADDON_EXTENSION])

    def test_a_github_tag_package_has_no_registry(self) -> None:
        config = self.packages["owner"]["languages"]["rust"]
        config["publicationMode"] = "github-tag"
        del config["registryId"]
        target = script.package_target(self.catalog_document, "owner", {}, "f" * 64)
        self.assertEqual(target["publicationMode"], "github-tag")
        self.assertNotIn("registryId", target)

    def test_a_dependency_needs_exactly_one_rust_provider(self) -> None:
        model = {"dependencyEdges": [{"from": ROOT_EXTENSION, "to": ADDON_EXTENSION}]}
        self.packages["other"] = {"rootExtension": ADDON_EXTENSION, "languages": {"rust": rust("other")}}
        with self.assertRaisesRegex(ValueError, "found 2"):
            script.package_target(self.catalog_document, "owner", model, "f" * 64)
        del self.packages["other"]
        del self.packages["addon"]["languages"]["rust"]
        with self.assertRaisesRegex(ValueError, "found 0"):
            script.package_target(self.catalog_document, "owner", model, "f" * 64)

    def test_the_package_target_is_written_as_yaml_the_emitter_reads_as_strings(self) -> None:
        target = script.package_target(self.catalog_document, "owner", {}, "f" * 64)
        text = yaml.safe_dump(target, sort_keys=False)
        self.assertIn("minimumRustVersion: '1.85'\n", text)
        self.assertEqual(yaml.safe_load(text), target)

    @unittest.skipIf(jsonschema is None, "jsonschema is not installed")
    def test_the_catalog_and_toolchain_lock_schemas_accept_rust_without_a_change(self) -> None:
        catalog = {
            "apiVersion": "runtimeconditions.io/package-catalog/v1alpha1",
            "kind": "RuntimeConditionsPackageCatalog",
            "repositoryUrl": "https://github.com/example/extensions",
            "packages": {
                "owner": {
                    "rootExtension": ROOT_EXTENSION,
                    "coreProfileSchemaVersion": "1.0.0",
                    "languages": {"rust": rust("owner")},
                }
            },
        }
        schema = yaml.safe_load((MODEL / "runtimeconditions.package-catalog.schema.yaml").read_text(encoding="utf-8"))
        jsonschema.Draft202012Validator(schema).validate(catalog)
        lock = yaml.safe_load((CI.parent / "toolchain.lock.yaml").read_text(encoding="utf-8"))
        self.assertEqual(lock["languages"]["rust"]["languageVersion"], "1.100.1")
        schema = yaml.safe_load((MODEL / "runtimeconditions.toolchain-lock.schema.yaml").read_text(encoding="utf-8"))
        jsonschema.Draft202012Validator(schema).validate(lock)

    def test_the_root_extension_is_read_from_the_catalog_and_checked_against_the_lock(self) -> None:
        source = b"extension: definition\n"
        self.write("catalog/owner/owner-v1.yaml", source.decode())
        lock = {
            "extensions": [
                {
                    "id": ROOT_EXTENSION,
                    "sourceBackend": "catalog",
                    "sourceLocator": "catalog:owner/owner-v1.yaml",
                    "sourceSha256": hashlib.sha256(source).hexdigest(),
                }
            ]
        }
        self.assertEqual(script.root_extension_source(self.root, lock, ROOT_EXTENSION), source)
        lock["extensions"][0]["sourceSha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "differs from the dependency lock"):
            script.root_extension_source(self.root, lock, ROOT_EXTENSION)
        lock["extensions"][0]["sourceLocator"] = "https:example.test/owner.yaml"
        with self.assertRaisesRegex(ValueError, "only catalog extension sources"):
            script.root_extension_source(self.root, lock, ROOT_EXTENSION)
        with self.assertRaisesRegex(ValueError, "exactly once"):
            script.root_extension_source(self.root, lock, ADDON_EXTENSION)

    def test_the_toolchain_lock_pins_the_emitter_toolchain_and_crates(self) -> None:
        emitter = CI.parent / "emitters/rust"
        lock = yaml.safe_load((CI.parent / "toolchain.lock.yaml").read_text(encoding="utf-8"))["languages"]["rust"]
        toolchain = tomllib.loads((emitter / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]
        self.assertEqual(toolchain["channel"], lock["languageVersion"])
        manifest = tomllib.loads((emitter / "Cargo.toml").read_text(encoding="utf-8"))
        pins = {}
        for section in ("dependencies", "dev-dependencies"):
            for name, value in manifest.get(section, {}).items():
                requirement = value if isinstance(value, str) else value["version"]
                self.assertRegex(requirement, r"^=[0-9]+\.[0-9]+\.[0-9]+$", name)
                pins[name] = requirement[1:]
        tools = dict(lock["tools"])
        # rustfmt and clippy come with the toolchain; the rest are the emitter's exact crate pins.
        self.assertTrue(tools.pop("rustfmt") and tools.pop("clippy"))
        self.assertEqual(tools, pins)

    def test_generation_needs_the_built_emitter(self) -> None:
        with patch.dict("os.environ", {}, clear=True), self.assertRaisesRegex(
            ValueError, "build the Rust emitter first"
        ):
            script.tools(self.root)
        built = self.root / "emitter"
        built.write_text("", encoding="utf-8")
        with patch.dict("os.environ", {"RC_RUST_EMITTER": str(built)}, clear=True):
            self.assertEqual(script.tools(self.root), built)

    def executable(self, name: str, body: str) -> Path:
        path = self.root.parent / name
        path.write_text(f"#!{sys.executable}\n" + textwrap.dedent(body), encoding="utf-8")
        path.chmod(0o755)
        return path

    def test_generation_runs_the_emitter_contract_and_assembles_the_crate(self) -> None:
        source = b"extension: owner\n"
        self.write("catalog/owner/owner-v1.yaml", source.decode())
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "package-target.schema.yaml", "src/main.rs"):
            self.write(f"{script.EMITTER}/{name}", f"{name}\n")
        model = {"rootExtension": {"id": ROOT_EXTENSION}, "dependencyEdges": [{"from": ROOT_EXTENSION, "to": ADDON_EXTENSION}]}
        lock = {
            "extensions": [
                {
                    "id": ROOT_EXTENSION,
                    "sourceLocator": "catalog:owner/owner-v1.yaml",
                    "sourceSha256": hashlib.sha256(source).hexdigest(),
                }
            ]
        }
        log = self.root.parent / "calls.log"
        rc = self.executable(
            "rc",
            f"""
            import sys
            from pathlib import Path
            args = sys.argv[1:]
            assert args[:2] == ["bindings", "normalize"], args
            assert args[args.index("--target") + 1] == "owner:rust", args
            Path(args[args.index("--output") + 1]).write_text({yaml.safe_dump(model)!r}, encoding="utf-8")
            Path(args[args.index("--dependency-lock-output") + 1]).write_text({yaml.safe_dump(lock)!r}, encoding="utf-8")
            """,
        )
        emitter = self.executable(
            "emitter",
            f"""
            import json, sys
            from pathlib import Path
            args = sys.argv[1:]
            with open({str(log)!r}, "a", encoding="utf-8") as stream:
                stream.write(json.dumps(args) + "\\n")
            command, options = args[0], dict(zip(args[1::2], args[2::2]))
            assert len(options) * 2 + 1 == len(args), args
            target = Path(options["--package-config"]).read_text(encoding="utf-8")
            assert "crateName: runtimeconditions-owner" in target, target
            if command == "emit":
                assert set(options) == {{"--model", "--package-config", "--output"}}, options
                package = Path(options["--output"])
                assert not package.exists(), package
                for name in ("Cargo.toml", "src/lib.rs", "src/bindings.rs", "runtimeconditions/runtimeconditions.bindings.yaml"):
                    (package / name).parent.mkdir(parents=True, exist_ok=True)
                    (package / name).write_text(name + "\\n", encoding="utf-8")
                print(json.dumps({{"output": str(package)}}))
            elif command == "verify":
                assert set(options) == {{"--model", "--package-config", "--input"}}, options
                print(json.dumps({{"api": [], "modelMapping": True}}))
            else:
                sys.exit(1)
            """,
        )
        work = self.root.parent / "work"
        work.mkdir()
        with patch.dict("os.environ", {"RC_RUST_EMITTER": str(emitter)}):
            package = script.generate(self.root, self.catalog_document, "owner", rc, Path("core.yaml"), work)
        calls = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
        self.assertEqual([call[0] for call in calls], ["emit", "verify"])
        self.assertEqual(calls[1][calls[1].index("--input") + 1], str(package))
        self.assertEqual(
            sorted(path.relative_to(package).as_posix() for path in package.rglob("*") if path.is_file()),
            [
                "Cargo.toml",
                "runtimeconditions.file-manifest.yaml",
                "runtimeconditions/runtimeconditions.binding-model.yaml",
                "runtimeconditions/runtimeconditions.bindings.yaml",
                "runtimeconditions/runtimeconditions.extension.yaml",
                "runtimeconditions/runtimeconditions.file-manifest.yaml",
                "src/bindings.rs",
                "src/lib.rs",
            ],
        )
        resources = package / "runtimeconditions"
        self.assertEqual((resources / script.EXTENSION_FILE).read_bytes(), source)
        self.assertEqual(yaml.safe_load((resources / script.MODEL_FILE).read_text(encoding="utf-8")), model)
        self.assertEqual((resources / script.FILE_MANIFEST).read_text(encoding="utf-8"), script.resource_manifest(resources))
        self.assertEqual((package / script.FILE_MANIFEST).read_text(encoding="utf-8"), script.file_manifest(package))
        target = yaml.safe_load((work / "owner.target.yaml").read_text(encoding="utf-8"))
        self.assertEqual(target["emitterSha256"], script.emitter_digest(self.root / script.EMITTER))
        self.assertEqual(target["dependencies"][0]["crateName"], "runtimeconditions-addon")

    def generated(self, files: dict[str, str]):
        def generate(root, catalog, key, rc, core, work):
            package = work / key
            for name, data in files.items():
                path = package / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(data, encoding="utf-8")
            return package

        return generate

    def test_update_replaces_the_committed_tree_and_check_compares_it(self) -> None:
        self.write("tooling/extension-bindings/packages.yaml", self.catalog.read_text(encoding="utf-8"))
        self.write("bindings/owner/rust/stale.txt", "old generated source\n")
        targets = select_targets(self.catalog, "owner:rust")
        files = {"Cargo.toml": "[package]\n", "src/bindings.rs": "new\n"}
        with patch.object(script, "generate", self.generated(files)):
            with self.assertRaisesRegex(ValueError, "stale.txt"):
                script.run(self.root, targets, Path("rc"), Path("core.yaml"), False)
            script.run(self.root, targets, Path("rc"), Path("core.yaml"), True)
            script.run(self.root, targets, Path("rc"), Path("core.yaml"), False)
        committed = self.root / "bindings/owner/rust"
        self.assertFalse((committed / "stale.txt").exists())
        self.assertEqual((committed / "src/bindings.rs").read_text(encoding="utf-8"), "new\n")

    def test_update_leaves_other_languages_alone(self) -> None:
        targets = select_targets(self.catalog, "owner:go")
        with patch.object(script, "generate") as generate:
            script.run(self.root, targets, Path("rc"), Path("core.yaml"), True)
        generate.assert_not_called()
        self.assertTrue((self.root / "bindings/owner/go/stale.go").exists())

    def test_rust_targets_carry_their_directory_and_exact_toolchain_version(self) -> None:
        self.assertIn(
            ("owner:rust", "bindings/owner/rust", "1.100.1"),
            select_targets(self.catalog, ""),
        )
        self.assertEqual(describe(select_targets(self.catalog, "owner:go,owner:rust")), "Go and Rust")

    def test_one_run_needs_one_exact_rust_version(self) -> None:
        self.packages["addon"]["languages"]["rust"]["languageVersion"] = "1.101.0"
        self.write_catalog()
        with self.assertRaisesRegex(ValueError, "one exact Rust version"):
            select_targets(self.catalog, "owner:rust,addon:rust")


if __name__ == "__main__":
    import unittest

    unittest.main()
