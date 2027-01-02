"""Contract checks for the first Amazon DynamoDB extension release."""

import hashlib
from pathlib import Path

import pytest
import yaml
from jsonschema import Draft202012Validator
from markdown_it import MarkdownIt

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[2]
RELEASE = ROOT / "releases/0.1.0/runtimeconditions.extension.yaml"
MODEL_SCHEMAS = REPO / "tooling/extension-bindings/model"
KIND = "aws.dynamodb"
SCOPES = ("table", "stream", "service")
SCOPE_COUNTS = {"table": 38, "stream": 3, "service": 25}
# SHA-256 of the sorted, newline-terminated operation names in the two pinned
# AWS Smithy models linked in the extension README.
SMITHY_OPERATION_NAMES_SHA256 = (
    "ad057d4d67cd3bd065da64005eaa193c18452a25dc83702f956660546fd34d2d"
)


def read_yaml(path):
    return yaml.safe_load(path.read_text(encoding="utf-8"))


@pytest.fixture(scope="module")
def release():
    return read_yaml(RELEASE)


@pytest.fixture(scope="module")
def validators(release):
    result = {}
    for entry in release["spec"]["schemas"]:
        schema = entry["schema"]
        Draft202012Validator.check_schema(schema)
        result[entry["appliesToInterfaceType"]] = Draft202012Validator(schema)
    assert set(result) == set(SCOPES)
    return result


def condition(scope, *operations, **fields):
    interface = {
        "type": scope,
        "operations": [{"name": operation} for operation in operations],
    }
    interface.update(fields)
    return {"kind": KIND, "interface": interface}


def test_release_validates_against_the_extension_semantic_schema(release):
    schema = read_yaml(MODEL_SCHEMAS / "runtimeconditions.extension-semantic.schema.yaml")
    Draft202012Validator(schema).validate(release)
    assert release["metadata"]["version"] == "0.1.0"
    assert [kind["name"] for kind in release["spec"]["kinds"]] == [KIND]


def test_accepts_operations_and_fields_for_each_scope(validators):
    validators["table"].validate(
        condition(
            "table",
            "GetItem",
            "PutItem",
            "Query",
            "UpdateItem",
            "TransactWriteItems",
            tableName="orders",
            billingMode="pay_per_request",
            tableClass="standard",
        )
    )
    validators["stream"].validate(
        condition(
            "stream",
            "DescribeStream",
            "GetShardIterator",
            "GetRecords",
            tableName="orders",
            viewType="new_and_old_images",
        )
    )
    validators["service"].validate(
        condition("service", "CreateTable", "ListTables", "DescribeLimits")
    )


def test_accepts_minimal_conditions_for_each_scope(validators):
    assert validators["table"].is_valid(condition("table", "GetItem"))
    assert validators["stream"].is_valid(condition("stream", "GetRecords"))
    assert validators["service"].is_valid(condition("service", "CreateTable"))


@pytest.mark.parametrize("scope", SCOPES)
def test_requires_a_nonempty_unique_operation_list(validators, scope):
    operation = {
        "table": "GetItem",
        "stream": "GetRecords",
        "service": "CreateTable",
    }[scope]
    assert not validators[scope].is_valid(condition(scope))
    assert not validators[scope].is_valid(condition(scope, operation, operation))
    value = condition(scope, operation)
    del value["interface"]["operations"]
    assert not validators[scope].is_valid(value)
    value = condition(scope, operation)
    value["interface"]["type"] = "unknown"
    assert not validators[scope].is_valid(value)


def test_rejects_operations_from_another_scope(validators):
    examples = {
        "table": ("GetItem", "CreateTable", "GetRecords"),
        "stream": ("GetRecords", "GetItem", "CreateTable"),
        "service": ("CreateTable", "GetItem", "GetRecords"),
    }
    for scope, (own, other_table_op, other_scope_op) in examples.items():
        assert validators[scope].is_valid(condition(scope, own))
        assert not validators[scope].is_valid(condition(scope, other_table_op))
        assert not validators[scope].is_valid(condition(scope, other_scope_op))
        assert not validators[scope].is_valid(condition(scope, "UnknownOperation"))


@pytest.mark.parametrize("scope", SCOPES)
def test_rejects_request_data_on_operations(validators, scope):
    operation = {
        "table": "PutItem",
        "stream": "GetRecords",
        "service": "CreateTable",
    }[scope]
    value = condition(scope, operation)
    value["interface"]["operations"][0]["TableName"] = "orders"
    assert not validators[scope].is_valid(value)
    value = condition(scope, operation)
    value["interface"]["operations"][0].pop("name")
    assert not validators[scope].is_valid(value)


def test_allows_fields_from_other_extensions_at_the_interface_level(validators):
    # Interface objects stay open so other extensions can add their fields,
    # such as env-configuration's configuration block.
    value = condition("table", "GetItem")
    value["interface"]["configuration"] = {
        "env": [{"property": "region", "name": "AWS_REGION"}]
    }
    assert validators["table"].is_valid(value)


def test_table_fields_are_validated(validators):
    for mode in ("provisioned", "pay_per_request"):
        assert validators["table"].is_valid(condition("table", "GetItem", billingMode=mode))
    assert not validators["table"].is_valid(condition("table", "GetItem", billingMode="on_demand"))

    for table_class in ("standard", "standard_infrequent_access"):
        assert validators["table"].is_valid(condition("table", "GetItem", tableClass=table_class))
    assert not validators["table"].is_valid(condition("table", "GetItem", tableClass="archive"))

    for table_name in ("orders", "orders_v2", "Orders-Table.1", "a" * 255):
        assert validators["table"].is_valid(condition("table", "GetItem", tableName=table_name))
    for table_name in ("ab", "a" * 256, "orders table", "orders/table", 42):
        assert not validators["table"].is_valid(
            condition("table", "GetItem", tableName=table_name)
        )


def test_stream_fields_are_validated(validators):
    for view_type in ("keys_only", "new_image", "old_image", "new_and_old_images"):
        assert validators["stream"].is_valid(condition("stream", "GetRecords", viewType=view_type))
    assert not validators["stream"].is_valid(condition("stream", "GetRecords", viewType="both"))

    for table_name in ("orders", "a" * 255):
        assert validators["stream"].is_valid(condition("stream", "GetRecords", tableName=table_name))
    for table_name in ("ab", "a" * 256, "orders table", 42):
        assert not validators["stream"].is_valid(
            condition("stream", "GetRecords", tableName=table_name)
        )


def test_accepts_core_condition_fields(validators):
    validators["table"].validate({**condition("table", "GetItem"), "optional": True})


def test_every_operation_matches_the_recorded_smithy_fingerprint_and_scope(
    release, validators
):
    assert [kind["name"] for kind in release["spec"]["kinds"]] == [KIND]
    operation_domains = {
        entry["targetType"]: entry
        for entry in release["spec"]["fieldValues"]
        if entry["field"] == "interface.operations[].name"
    }
    assert set(operation_domains) == set(SCOPES)

    operations = []
    counts = {}
    for scope, domain in operation_domains.items():
        values = domain["values"]
        counts[scope] = len(values)
        assert set(domain["valueDescriptions"]) == set(values)
        assert all(
            len(description.strip()) >= 5
            for description in domain["valueDescriptions"].values()
        )
        interface = validators[scope].schema["properties"]["interface"]
        items = interface["properties"]["operations"]["items"]
        assert items["properties"]["name"]["enum"] == values
        for operation in values:
            for candidate, validator in validators.items():
                assert validator.is_valid(condition(candidate, operation)) == (
                    candidate == scope
                ), (operation, candidate)
            assert not validators[scope].is_valid(
                {**condition(scope, operation), "kind": "other"}
            )
        operations.extend(values)

    assert counts == SCOPE_COUNTS
    assert len(operations) == len(set(operations)) == 66
    digest = hashlib.sha256(("\n".join(sorted(operations)) + "\n").encode()).hexdigest()
    assert digest == SMITHY_OPERATION_NAMES_SHA256


def test_enum_field_values_match_the_schemas(release, validators):
    enum_domains = {
        (entry["targetType"], entry["field"]): entry
        for entry in release["spec"]["fieldValues"]
        if entry["field"] != "interface.operations[].name"
    }
    assert set(enum_domains) == {
        ("table", "interface.billingMode"),
        ("table", "interface.tableClass"),
        ("stream", "interface.viewType"),
    }
    for (scope, field), domain in enum_domains.items():
        values = domain["values"]
        assert values == list(dict.fromkeys(values))
        assert set(domain["valueDescriptions"]) == set(values)
        assert all(
            len(description.strip()) >= 5
            for description in domain["valueDescriptions"].values()
        )
        interface = validators[scope].schema["properties"]["interface"]
        property_name = field.rsplit(".", 1)[1]
        assert interface["properties"][property_name]["enum"] == values


def test_readme_usage_matches_the_example_profiles(validators, release):
    tokens = MarkdownIt().parse((ROOT / "README.md").read_text(encoding="utf-8"))
    fences = [yaml.safe_load(token.content) for token in tokens if token.type == "fence"]
    assert len(fences) == 4
    table_usage, table_profile, stream_usage, stream_profile = fences
    for usage, profile, filename in (
        (table_usage, table_profile, "table-access-profile.yaml"),
        (stream_usage, stream_profile, "stream-consumer-profile.yaml"),
    ):
        assert profile == read_yaml(ROOT / "examples" / filename)
        assert profile["conditions"] == [usage]
        assert profile["extensions"] == [
            release["metadata"]["id"] + ":" + release["metadata"]["version"]
        ]
        validators[usage["interface"]["type"]].validate(usage)


def test_release_and_binding_registration(release):
    catalog = read_yaml(REPO / "tooling/extension-bindings/packages.yaml")
    for document, name in (
        (release, "runtimeconditions.extension-semantic.schema.yaml"),
        (catalog, "runtimeconditions.package-catalog.schema.yaml"),
    ):
        Draft202012Validator(read_yaml(MODEL_SCHEMAS / name)).validate(document)
    package = catalog["packages"]["aws-dynamodb"]
    assert package["rootExtension"] == release["metadata"]["id"]
    assert package["coreProfileSchemaVersion"] == "0.4.0"
    assert set(package["languages"]) == {"go", "python", "typescript", "java", "rust"}
    assert all(entry["version"] == "0.1.0" for entry in package["languages"].values())
