"""Contract checks for the MCP tool-server extension."""

import unittest
from pathlib import Path

import yaml
from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]
REPOSITORY = ROOT.parents[2]
DEFINITION = ROOT / "releases/0.1.0/runtimeconditions.extension.yaml"
EXTENSION_ID = (
    "https://runtimeconditions.io/extensions/rc/mcp/0.1.0/"
    "runtimeconditions.extension.yaml"
)


class McpExtensionTest(unittest.TestCase):
    def setUp(self):
        self.assertTrue(DEFINITION.is_file(), "MCP release is missing")
        self.definition = yaml.safe_load(DEFINITION.read_text(encoding="utf-8"))

    def validator(self):
        matching = [
            entry
            for entry in self.definition["spec"]["schemas"]
            if entry["appliesToInterfaceType"] == "streamable_http"
        ]
        self.assertEqual(len(matching), 1)
        return Draft202012Validator(matching[0]["schema"])

    def assert_valid(self, interface):
        condition = {"kind": "rc.tool_server", "interface": interface}
        self.assertEqual(list(self.validator().iter_errors(condition)), [])

    def assert_invalid(self, interface):
        condition = {"kind": "rc.tool_server", "interface": interface}
        self.assertTrue(list(self.validator().iter_errors(condition)))

    def test_release_identity_and_package_registration(self):
        self.assertEqual(self.definition["metadata"]["id"], EXTENSION_ID)
        self.assertEqual(self.definition["metadata"]["version"], "0.1.0")
        self.assertEqual(
            [entry["name"] for entry in self.definition["spec"]["kinds"]],
            ["rc.tool_server"],
        )
        self.assertEqual(
            [entry["name"] for entry in self.definition["spec"]["interfaceTypes"]],
            ["streamable_http"],
        )
        packages = yaml.safe_load(
            (REPOSITORY / "tooling/extension-bindings/packages.yaml").read_text(
                encoding="utf-8"
            )
        )
        self.assertEqual(packages["packages"]["mcp"]["rootExtension"], EXTENSION_ID)

    def test_server_only_condition_is_valid(self):
        self.assert_valid(
            {"type": "streamable_http", "server": "io.example/search"}
        )

    def test_complete_condition_and_auth_modes_are_valid(self):
        for auth in ("none", "oauth", "bearer"):
            with self.subTest(auth=auth):
                self.assert_valid(
                    {
                        "type": "streamable_http",
                        "server": "io.example/search",
                        "tools": ["search", "fetch"],
                        "auth": auth,
                    }
                )

    def test_required_and_typed_fields_are_checked(self):
        base = {"type": "streamable_http", "server": "io.example/search"}
        self.assert_invalid({"type": "streamable_http"})
        self.assert_invalid({**base, "server": 42})
        self.assert_invalid({**base, "tools": "search"})
        self.assert_invalid({**base, "tools": ["search", 42]})
        self.assert_invalid({**base, "auth": "basic"})
        self.assert_invalid({**base, "auth": False})

    def test_profile_example_uses_the_release_schema(self):
        profile = yaml.safe_load(
            (ROOT / "examples/streamable-http-profile.yaml").read_text(
                encoding="utf-8"
            )
        )
        self.assertIn(f"{EXTENSION_ID}:0.1.0", profile["extensions"])
        self.assertEqual(len(profile["conditions"]), 1)
        condition = profile["conditions"][0]
        self.assertEqual(condition["name"], "search-server")
        self.assertEqual(list(self.validator().iter_errors(condition)), [])


if __name__ == "__main__":
    unittest.main()
