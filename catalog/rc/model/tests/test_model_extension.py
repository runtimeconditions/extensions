"""Contract checks for the first model extension release."""

from pathlib import Path

import pytest
import yaml
from jsonschema import Draft202012Validator
from markdown_it import MarkdownIt

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[2]
RELEASE = ROOT / "releases/0.1.0/runtimeconditions.extension.yaml"
SCHEMAS = REPO / "tooling/extension-bindings/model"
EXTENSION_ID = (
    "https://runtimeconditions.io/extensions/rc/model/0.1.0/"
    "runtimeconditions.extension.yaml"
)
GENERATION_TYPES = [
    "openai_chat_completions",
    "openai_responses",
    "anthropic_messages",
    "gemini_generate_content",
    "gemini_interactions",
    "bedrock_converse",
]
EMBEDDING_TYPES = ["openai_embeddings", "gemini_embed_content"]
OPENAI_SETTINGS = {"baseUrl", "apiKey", "organization", "project"}
CONFIGURATION_SETTINGS = {
    "openai_chat_completions": OPENAI_SETTINGS,
    "openai_responses": OPENAI_SETTINGS,
    "openai_embeddings": OPENAI_SETTINGS,
    "anthropic_messages": {"baseUrl", "apiKey"},
    "gemini_generate_content": {"baseUrl", "apiKey"},
    "gemini_interactions": {"baseUrl", "apiKey"},
    "gemini_embed_content": {"baseUrl", "apiKey"},
    "bedrock_converse": {"region", "apiKey", "baseUrl"},
}
ALL_SETTINGS = set().union(*CONFIGURATION_SETTINGS.values())
KEY = {"property": "apiKey", "name": "MODEL_KEY"}
CONFIGURATION_FIELDS = [
    "configuration.env[].property",
    "configuration.alternatives[].env[].property",
]
KNOWN_CAPABILITIES = {
    "vision",
    "tool_use",
    "structured_output",
    "streaming",
    "reasoning",
    "pdf_input",
}
EXAMPLES = ["support-assistant-profile.yaml", "invoice-reader-profile.yaml"]


def read_yaml(path):
    return yaml.safe_load(path.read_text(encoding="utf-8"))


@pytest.fixture(scope="module")
def release():
    return read_yaml(RELEASE)


class TypeValidator:
    """Checks a Condition against every schema that applies to one interface type."""

    def __init__(self, schemas):
        self.validators = [Draft202012Validator(schema) for schema in schemas]

    def validate(self, document):
        for validator in self.validators:
            validator.validate(document)

    def is_valid(self, document):
        return all(validator.is_valid(document) for validator in self.validators)


@pytest.fixture(scope="module")
def schema_ids(release):
    result = {}
    for entry in release["spec"]["schemas"]:
        assert entry["appliesToKind"] == "rc.model"
        Draft202012Validator.check_schema(entry["schema"])
        result.setdefault(entry["appliesToInterfaceType"], []).append(entry["id"])
    return result


@pytest.fixture(scope="module")
def validators(release):
    schemas = {}
    for entry in release["spec"]["schemas"]:
        schemas.setdefault(entry["appliesToInterfaceType"], []).append(entry["schema"])
    return {name: TypeValidator(items) for name, items in schemas.items()}


def condition(interface_type, configuration=None, **fields):
    result = {"kind": "rc.model", "interface": {"type": interface_type, **fields}}
    if configuration is not None:
        result["configuration"] = configuration
    return result


def env(*pairs):
    return [{"property": prop, "name": name} for prop, name in pairs]


def test_release_identity_and_package_registration(release):
    assert release["metadata"]["id"] == EXTENSION_ID
    assert release["metadata"]["version"] == "0.1.0"
    assert [kind["name"] for kind in release["spec"]["kinds"]] == ["rc.model"]
    catalog = read_yaml(REPO / "tooling/extension-bindings/packages.yaml")
    for document, schema_name in [
        (release, "runtimeconditions.extension-semantic.schema.yaml"),
        (catalog, "runtimeconditions.package-catalog.schema.yaml"),
    ]:
        Draft202012Validator(read_yaml(SCHEMAS / schema_name)).validate(document)
    package = catalog["packages"]["model"]
    assert package["rootExtension"] == EXTENSION_ID
    assert set(package["languages"]) == {"go", "python", "typescript", "java"}


def test_every_interface_type_has_an_interface_and_a_configuration_schema(release, schema_ids):
    declared = {entry["name"] for entry in release["spec"]["interfaceTypes"]}
    assert declared == set(GENERATION_TYPES + EMBEDDING_TYPES)
    assert set(schema_ids) == declared
    for interface_type, ids in schema_ids.items():
        base = "rc-model-" + interface_type.replace("_", "-")
        assert sorted(ids) == [base, base + "-configuration"]


@pytest.mark.parametrize("interface_type", GENERATION_TYPES + EMBEDDING_TYPES)
def test_type_alone_is_enough(validators, interface_type):
    validators[interface_type].validate(condition(interface_type))
    validators[interface_type].validate(
        {**condition(interface_type), "name": "model", "optional": True}
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES)
def test_generation_types_accept_capabilities_and_context(validators, interface_type):
    validators[interface_type].validate(
        condition(
            interface_type,
            capabilities=["vision", "tool_use", "computer_use"],
            minContextTokens=128000,
        )
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES)
@pytest.mark.parametrize(
    "capabilities",
    [[], ["vision", "vision"], [""], ["Vision"], ["tool-use"], ["tool use"], ["_x"], [1], "vision"],
)
def test_rejects_bad_capabilities(validators, interface_type, capabilities):
    assert not validators[interface_type].is_valid(
        condition(interface_type, capabilities=capabilities)
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES)
@pytest.mark.parametrize("tokens", [0, -1, 1.5, "128000", None])
def test_rejects_bad_context_size(validators, interface_type, tokens):
    assert not validators[interface_type].is_valid(
        condition(interface_type, minContextTokens=tokens)
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES)
def test_dimensions_only_on_embeddings(validators, interface_type):
    assert not validators[interface_type].is_valid(
        condition(interface_type, dimensions=1536)
    )


@pytest.mark.parametrize("interface_type", EMBEDDING_TYPES)
def test_embeddings_accept_dimensions_only(validators, interface_type):
    embeddings = validators[interface_type]
    embeddings.validate(condition(interface_type, dimensions=1536))
    for dimensions in (0, -1, 1.5, "1536"):
        assert not embeddings.is_valid(condition(interface_type, dimensions=dimensions))
    assert not embeddings.is_valid(condition(interface_type, capabilities=["vision"]))
    assert not embeddings.is_valid(condition(interface_type, minContextTokens=8192))


@pytest.mark.parametrize("interface_type", GENERATION_TYPES + EMBEDDING_TYPES)
@pytest.mark.parametrize(
    "field", [{"model": "gpt-5"}, {"baseUrl": "https://api.example.com"}, {"apiKey": "x"}, {"region": "us-east-1"}]
)
def test_rejects_model_names_and_connection_settings(validators, interface_type, field):
    assert not validators[interface_type].is_valid(condition(interface_type, **field))


@pytest.mark.parametrize("interface_type", GENERATION_TYPES)
@pytest.mark.parametrize("other", EMBEDDING_TYPES)
def test_schema_checks_its_own_type(validators, interface_type, other):
    assert not validators[interface_type].is_valid(condition(other))
    assert not validators[other].is_valid(condition(interface_type))


def test_condition_fields_from_other_extensions_are_allowed(validators):
    validators["openai_chat_completions"].validate(
        {**condition("openai_chat_completions"), "replicas": 3}
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES + EMBEDDING_TYPES)
def test_configuration_accepts_every_setting_of_its_type(validators, interface_type):
    settings = sorted(CONFIGURATION_SETTINGS[interface_type])
    entries = [
        {
            "property": prop,
            "name": "MODEL_" + prop.upper(),
            "sensitive": prop == "apiKey",
            "required": True,
        }
        for prop in settings
    ]
    validators[interface_type].validate(condition(interface_type, {"env": entries}))
    validators[interface_type].validate(
        condition(interface_type, {"alternatives": [{"env": entries[:1]}, {"env": entries}]})
    )


@pytest.mark.parametrize("interface_type", GENERATION_TYPES + EMBEDDING_TYPES)
def test_configuration_rejects_settings_of_other_types(validators, interface_type):
    others = sorted(ALL_SETTINGS - CONFIGURATION_SETTINGS[interface_type])
    for prop in others + ["url", "model", "token"]:
        configuration = {"env": env((prop, "MODEL_SETTING"))}
        assert not validators[interface_type].is_valid(condition(interface_type, configuration))
        alternatives = {"alternatives": [configuration, {"env": env(("apiKey", "MODEL_KEY"))}]}
        assert not validators[interface_type].is_valid(condition(interface_type, alternatives))


@pytest.mark.parametrize("interface_type", GENERATION_TYPES + EMBEDDING_TYPES)
@pytest.mark.parametrize(
    "configuration",
    [
        {},
        {"env": []},
        {"env": [{"property": "apiKey"}]},
        {"env": [{"name": "MODEL_KEY"}]},
        {"env": [{"property": "apiKey", "name": ""}]},
        {"env": [{"property": "apiKey", "name": "1KEY"}]},
        {"env": [{"property": "apiKey", "name": "MODEL KEY"}]},
        {"env": [{"property": "apiKey", "name": "MODEL_KEY", "value": "secret"}]},
        {"env": [{"property": "apiKey", "name": "MODEL_KEY", "sensitive": "yes"}]},
        {"env": [{"property": "apiKey", "name": "MODEL_KEY", "required": "yes"}]},
        {"env": [KEY, KEY]},
        {"env": [{"property": "apiKey", "name": "MODEL_KEY"}], "alternatives": []},
        {"alternatives": [{"env": [{"property": "apiKey", "name": "MODEL_KEY"}]}]},
        {"alternatives": [{"env": [{"property": "apiKey", "name": "A"}]}, {"env": []}]},
        {"alternatives": [{"env": [KEY]}, KEY]},
        {"apiKey": "MODEL_KEY"},
        ["MODEL_KEY"],
        "MODEL_KEY",
    ],
)
def test_configuration_rejects_bad_shapes(validators, interface_type, configuration):
    assert not validators[interface_type].is_valid(condition(interface_type, configuration))


def test_configuration_settings_are_listed_for_every_type(release):
    spec = release["spec"]
    for interface_type, settings in CONFIGURATION_SETTINGS.items():
        schema = next(
            entry["schema"]
            for entry in spec["schemas"]
            if entry["id"] == "rc-model-" + interface_type.replace("_", "-") + "-configuration"
        )
        assert set(schema["$defs"]["envInput"]["properties"]["property"]["enum"]) == settings
        for field in CONFIGURATION_FIELDS:
            [domain] = [
                entry
                for entry in spec["fieldValues"]
                if entry["field"] == field and entry["targetType"] == interface_type
            ]
            assert set(domain["values"]) == settings
            assert set(domain["valueDescriptions"]) == settings
    [field] = spec["conditionFields"]
    assert field["name"] == "configuration"
    assert field["appliesToKinds"] == ["rc.model"]
    assert set(field["appliesToInterfaceTypes"]) == set(CONFIGURATION_SETTINGS)


def test_known_capabilities_are_listed_for_every_generation_type(release, validators):
    domains = {
        entry["targetType"]: entry
        for entry in release["spec"]["fieldValues"]
        if entry["field"] == "interface.capabilities[]"
    }
    assert set(domains) == set(GENERATION_TYPES)
    for interface_type, domain in domains.items():
        values = set(domain["values"])
        assert KNOWN_CAPABILITIES <= values
        assert set(domain["valueDescriptions"]) == values
        validators[interface_type].validate(
            condition(interface_type, capabilities=sorted(values))
        )
    assert "audio_input" not in domains["openai_responses"]["values"]
    assert "audio_input" not in domains["anthropic_messages"]["values"]


def test_description_examples_are_valid(release, validators):
    spec = release["spec"]
    texts = [entry["description"] for entry in spec["kinds"] + spec["interfaceTypes"]]
    examples = [
        yaml.safe_load(token.content)
        for text in texts
        for token in MarkdownIt().parse(text)
        if token.type == "fence" and token.info == "condition"
    ]
    assert {example["interface"]["type"] for example in examples} == set(validators)
    for example in examples:
        validators[example["interface"]["type"]].validate(example)


def test_readme_examples_match_profiles(release, validators):
    tokens = MarkdownIt().parse((ROOT / "README.md").read_text(encoding="utf-8"))
    blocks = [yaml.safe_load(token.content) for token in tokens if token.type == "fence"]
    assert len(blocks) == 2 * len(EXAMPLES)
    for index, filename in enumerate(EXAMPLES):
        declarations, profile = blocks[2 * index], blocks[2 * index + 1]
        assert profile == read_yaml(ROOT / "examples" / filename)
        assert profile["extensions"] == [
            release["metadata"]["id"] + ":" + release["metadata"]["version"]
        ]
        assert profile["conditions"] == declarations
        for declaration in declarations:
            validators[declaration["interface"]["type"]].validate(declaration)
    profiles = blocks[1::2]
    assert any("configuration" in item for profile in profiles for item in profile["conditions"])
