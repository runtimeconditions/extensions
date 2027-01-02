# Amazon DynamoDB extension

An AWS-specific Runtime Conditions extension for Amazon DynamoDB. It describes a
workload that needs DynamoDB tables, streams and table operations, and the
DynamoDB or DynamoDB Streams API operations it calls. A downstream adapter may
fulfill it with a compatible implementation, but the vocabulary describes Amazon
DynamoDB, not a generic document store.

The first release is [`0.1.0`](releases/0.1.0/runtimeconditions.extension.yaml).
It covers all 66 operations of the pinned DynamoDB and DynamoDB Streams Smithy
models. See [Design and provenance](docs/design-and-provenance.md) for the
adapter decisions behind each field and the exclusions from this release.

## Interface types

| Interface type | Use it for |
| --- | --- |
| `table` | One existing table. The workload reads and writes items, queries or scans the table, uses PartiQL and transactions, or changes the table's settings, backups, policy, tags and stream configuration. |
| `stream` | Change records from the stream of one existing table. The workload calls DynamoDB Streams operations on that stream. |
| `service` | Operations that do not bind to one existing table: creating tables, account-level backups, exports, imports, global tables, bulk operations, and listing tables or streams. |

## Interface fields

| Field | Types | What it says |
| --- | --- | --- |
| `tableName` | `table`, `stream` | A fixed table name, 3 to 255 characters. Leave it out to let the platform choose or create the table. |
| `billingMode` | `table` | `provisioned` or `pay_per_request`. Leave it out if either billing mode works. |
| `tableClass` | `table` | `standard` or `standard_infrequent_access`. Leave it out if either table class works. |
| `viewType` | `stream` | The item image that stream records must include: `keys_only`, `new_image`, `old_image` or `new_and_old_images`. Leave it out to let the platform choose. |
| `operations` | all (required) | The API operations the workload calls, each listed once. Use the exact DynamoDB or DynamoDB Streams API operation names. |

Operation entries name API operations, not IAM actions. An adapter may translate
operations into permissions, provisioning and platform-specific bindings.

## What this release does not own

An AWS account, Region, endpoint, credentials, environment variables and resource
identifiers are supplied by the platform and are not part of this extension. Key
schemas, secondary indexes, provisioned capacity values, auto scaling policies,
Kinesis destinations, S3 buckets for exports or imports, and backup names stay in
the workload's request data or in the extensions that own those resources.

All fields are optional requirements with no implicit defaults. Omitted settings
leave the choice to the platform. A setting that is written must match the real
resource; if the platform cannot meet it, the Condition is unfulfilled.

## Read and write items in one table

Declare one `table` Condition with the operations the workload calls:

```yaml
name: orders-table
kind: aws.dynamodb
interface:
  type: table
  tableName: orders
  billingMode: pay_per_request
  operations:
    - name: GetItem
    - name: PutItem
    - name: Query
```

This is the [resulting profile](examples/table-access-profile.yaml):

```yaml
apiVersion: runtimeconditions.io/v1alpha1
kind: RuntimeConditionsProfile
metadata:
  name: orders-table-access
workload:
  uri: https://example.com/orders-service
extensions:
  - https://runtimeconditions.io/extensions/aws/dynamodb/0.1.0/runtimeconditions.extension.yaml:0.1.0
conditions:
  - name: orders-table
    kind: aws.dynamodb
    interface:
      type: table
      tableName: orders
      billingMode: pay_per_request
      operations:
        - name: GetItem
        - name: PutItem
        - name: Query
```

## Read change records from a table stream

Declare one `stream` Condition for a workload that reads a table's change records:

```yaml
name: orders-table-stream
kind: aws.dynamodb
interface:
  type: stream
  tableName: orders
  viewType: new_and_old_images
  operations:
    - name: DescribeStream
    - name: GetShardIterator
    - name: GetRecords
```

This is the [resulting profile](examples/stream-consumer-profile.yaml):

```yaml
apiVersion: runtimeconditions.io/v1alpha1
kind: RuntimeConditionsProfile
metadata:
  name: orders-stream-reader
workload:
  uri: https://example.com/orders-stream-reader
extensions:
  - https://runtimeconditions.io/extensions/aws/dynamodb/0.1.0/runtimeconditions.extension.yaml:0.1.0
conditions:
  - name: orders-table-stream
    kind: aws.dynamodb
    interface:
      type: stream
      tableName: orders
      viewType: new_and_old_images
      operations:
        - name: DescribeStream
        - name: GetShardIterator
        - name: GetRecords
```

## API source

The release was written by hand from two AWS Smithy models in
[`aws/api-models-aws`](https://github.com/aws/api-models-aws).

| Service | Model path | Pinned commit | Model SHA-256 |
| --- | --- | --- | --- |
| DynamoDB (`2012-08-10`) | `models/dynamodb/service/2012-08-10/dynamodb-2012-08-10.json` | `6e027ccaf32dece4349cd0f645a98c4e92ffc84b` | `a6e190a308307a5ad3f6514771fb25866db4e1755425fd6e3c1a690c364b7ca3` |
| DynamoDB Streams (`2012-08-10`) | `models/dynamodb-streams/service/2012-08-10/dynamodb-streams-2012-08-10.json` | `b9e87f8f5cd7416169cd7d99811606cb70337358` | `f89abeea74b343d055767d165b1030bb6ae3d85be2de6761a74ed3fc9133f70b` |

The Smithy service shapes are `com.amazonaws.dynamodb#DynamoDB_20120810` with 62
operations and `com.amazonaws.dynamodbstreams#DynamoDBStreams_20120810` with 4
operations. Every one appears once in the release, in one interface type.

The three interface types are an extension-owner grouping of the operations by
resource context:

- `table` holds the 38 operations that work on one existing table, including item
  access, PartiQL, transactions, stream configuration, point-in-time recovery,
  backups, exports, policies, tags and helper operations.
- `stream` holds the 3 DynamoDB Streams operations that read one table's stream:
  `DescribeStream`, `GetShardIterator` and `GetRecords`.
- `service` holds the 25 operations that do not bind to one existing table,
  including `CreateTable`, `ListTables`, `ImportTable`, backup and export
  management, global tables and bulk operations.

`billingMode`, `tableClass` and `viewType` come from the DynamoDB control-plane
request values `BillingMode`, `TableClass` and `StreamViewType`. They use
extension-owned lowercase values and have no implicit defaults.
