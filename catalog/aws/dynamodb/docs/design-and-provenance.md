# DynamoDB design and provenance

## Authoritative source

The API authority is AWS's public Smithy JSON models in
[`aws/api-models-aws`](https://github.com/aws/api-models-aws), not an SDK-specific
API file or the DynamoDB developer guide alone.

| Source coordinate | DynamoDB | DynamoDB Streams |
| --- | --- | --- |
| Repository | https://github.com/aws/api-models-aws | https://github.com/aws/api-models-aws |
| Commit | `6e027ccaf32dece4349cd0f645a98c4e92ffc84b` | `b9e87f8f5cd7416169cd7d99811606cb70337358` |
| Model commit date | 2026-11-04 | 2026-11-16 |
| Model path | `models/dynamodb/service/2012-08-10/dynamodb-2012-08-10.json` | `models/dynamodb-streams/service/2012-08-10/dynamodb-streams-2012-08-10.json` |
| Smithy service shape | `com.amazonaws.dynamodb#DynamoDB_20120810` | `com.amazonaws.dynamodbstreams#DynamoDBStreams_20120810` |
| Smithy version | `2.0` | `2.0` |
| API version | `2012-08-10` | `2012-08-10` |
| Service operations | 62 | 4 |
| Source bytes SHA-256 | `a6e190a308307a5ad3f6514771fb25866db4e1755425fd6e3c1a690c364b7ca3` | `f89abeea74b343d055767d165b1030bb6ae3d85be2de6761a74ed3fc9133f70b` |
| Inspection date | 2026-12-20 | 2026-12-20 |

The [DynamoDB model](https://github.com/aws/api-models-aws/blob/6e027ccaf32dece4349cd0f645a98c4e92ffc84b/models/dynamodb/service/2012-08-10/dynamodb-2012-08-10.json)
and the [DynamoDB Streams model](https://github.com/aws/api-models-aws/blob/b9e87f8f5cd7416169cd7d99811606cb70337358/models/dynamodb-streams/service/2012-08-10/dynamodb-streams-2012-08-10.json)
establish the operation names, required request members, enums and documentation
used here. The source hashes identify the downloaded JSON bytes, not extension
semantics. The models are referenced rather than copied into this extension.

The models contain 66 distinct operations in total: 62 DynamoDB operations and
4 DynamoDB Streams operations. No operation name appears in both models.

AWS's [DynamoDB service authorization reference](https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazondynamodb.html)
informs the platform-owned mapping from operations to IAM actions. It does not
define additional vocabulary in this extension. AWS's [table naming rules](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/HowItWorks.NamingRulesDataTypes.html)
define the `TableName` string constraints used in the table and stream schemas.
The [CreateTable](https://docs.aws.amazon.com/amazondynamodb/latest/APIReference/API_CreateTable.html),
[UpdateTable](https://docs.aws.amazon.com/amazondynamodb/latest/APIReference/API_UpdateTable.html)
and [StreamSpecification](https://docs.aws.amazon.com/amazondynamodb/latest/APIReference/API_StreamSpecification.html)
documentation establish the semantics of `BillingMode`, `TableClass` and
`StreamViewType`. These are living documents consulted on the inspection date,
not immutable snapshots.

## Fields and adapter decisions

| Vocabulary | Adapter decision | Why a coarser requirement is insufficient |
| --- | --- | --- |
| `aws.dynamodb` | Select or verify an implementation with Amazon DynamoDB semantics | A generic database or document-store requirement does not establish DynamoDB API, table or stream compatibility |
| `interface.type` | Distinguish table-scoped, stream-scoped and service-scoped requests | The three domains have different resource context and authorization scope; an account-level export is not permission on one table |
| `operations[].name` | Check API support and derive authorization on the resolved resources | Broad read/write/admin access loses which operation the workload performs, and single versus batch calls remain different API surfaces even when AWS maps them to one permission |
| `tableName` (`table`, `stream`) | Bind or create the one table the workload is written against | A logical reference alone cannot bind when the workload code or configuration names a fixed table |
| `billingMode` (`table`) | Select or verify provisioned capacity or on-demand capacity for the table | The two modes differ in capacity planning, cost model and throttling behavior, so an adapter cannot assume one when the workload requires the other |
| `tableClass` (`table`) | Select or verify the Standard or Standard-Infrequent Access storage class | The classes differ in storage pricing and throughput behavior, and a table cannot use both |
| `viewType` (`stream`) | Enable or verify the stream view type on the table that feeds the stream | A consumer that reads previous values needs a different record payload from one that reads only keys or only new values |

## Interface grouping

The Smithy service lists operations without interface groups. The three groups
are extension-owner decisions based on the API domain and the request's resource
context:

- `table` covers the 38 DynamoDB operations that work on one existing table:
  item access, queries and scans, PartiQL, transactions, vector search, bulk
  writes into a table, stream configuration, point-in-time recovery, backups
  created from the table, exports from the table, access policies, tags, and
  table or replica settings. `DeleteTable` belongs here for the same reason
  `DeleteQueue` belongs to `queue` in the SQS extension: it acts on one existing
  table.
- `stream` covers the 3 DynamoDB Streams operations that read one table's stream:
  `DescribeStream`, `GetShardIterator` and `GetRecords`.
- `service` covers the 25 operations that do not target one existing table:
  `CreateTable`, `ListTables`, `ImportTable`, the restore operations that create
  a new table, global table operations, backup, export, import and bulk-operation
  management keyed by ARN or request token, account-level listings and limits,
  and `ListStreams`, which lists streams in the account and Region rather than
  reading one stream.

The complete grouping is:

| Interface type | Operations |
| --- | --- |
| `table` (38) | BatchExecuteStatement, BatchGetItem, BatchWriteItem, CreateBackup, DeleteItem, DeleteResourcePolicy, DeleteTable, DescribeContinuousBackups, DescribeContributorInsights, DescribeKinesisStreamingDestination, DescribeTable, DescribeTableReplicaAutoScaling, DescribeTimeToLive, DisableKinesisStreamingDestination, EnableKinesisStreamingDestination, ExecuteStatement, ExecuteTransaction, ExportTableToPointInTime, GetItem, GetResourcePolicy, ListTagsOfResource, PutItem, PutResourcePolicy, Query, Scan, SearchVectors, StartBulkPutItems, TagResource, TransactGetItems, TransactWriteItems, UntagResource, UpdateContinuousBackups, UpdateContributorInsights, UpdateItem, UpdateKinesisStreamingDestination, UpdateTable, UpdateTableReplicaAutoScaling, UpdateTimeToLive |
| `stream` (3) | DescribeStream, GetRecords, GetShardIterator |
| `service` (25) | CancelBulkOperation, CreateGlobalTable, CreateTable, DeleteBackup, DescribeBackup, DescribeBulkOperation, DescribeEndpoints, DescribeExport, DescribeGlobalTable, DescribeGlobalTableSettings, DescribeImport, DescribeLimits, ImportTable, ListBackups, ListBulkOperations, ListContributorInsights, ListExports, ListGlobalTables, ListImports, ListStreams, ListTables, RestoreTableFromBackup, RestoreTableToPointInTime, UpdateGlobalTable, UpdateGlobalTableSettings |

Boundary decisions worth recording:

- `CreateBackup` takes a table name and is in `table`. `DescribeBackup` and
  `DeleteBackup` take a backup ARN and are in `service`.
- `ExportTableToPointInTime` takes a table ARN and is in `table`.
  `DescribeExport` and `ListExports` are in `service`.
- `DescribeContributorInsights` and `UpdateContributorInsights` require a table
  name and are in `table`. `ListContributorInsights` accepts an optional table
  name and is in `service`.
- `StartBulkPutItems` takes a table name and is in `table`.
  `DescribeBulkOperation`, `CancelBulkOperation` and `ListBulkOperations` are in
  `service`.
- `RestoreTableFromBackup` and `RestoreTableToPointInTime` create a new table
  and are in `service`.
- `PutResourcePolicy`, `GetResourcePolicy` and `DeleteResourcePolicy` take a
  table or stream ARN and are in `table`.
- DynamoDB Streams operations share this extension because their IAM actions sit
  under the `dynamodb` service prefix and a stream belongs to a table.
  `ListStreams` is in `service` because it lists streams rather than reading one.

There is one operation vocabulary and no `permissions` field or IAM action enum.
Platform-supplied mapping owns the translation into applicable actions, resource
scope and dependent permissions. Operation objects contain only `name`. The
extension retains all 66 canonical Smithy operations, so a future SDK mapping can
reference them directly.

## Configuration and field semantics

All fields are optional requirements with no implicit defaults. Omitted settings
leave the choice to the platform; omission never imports an AWS API default. A
supplied value is an exact requirement. If the selected table does not match an
explicit value, the adapter must report the Condition as unfulfilled instead of
silently substituting another value.

- `tableName` uses the model's `com.amazonaws.dynamodb#TableName` constraints:
  3 to 255 characters from `[a-zA-Z0-9_.-]`. The same shape is used for stream
  Conditions, where it names the table whose stream is read.
- `billingMode` maps the model's `BillingMode` enum to extension-owned lowercase
  values: `PROVISIONED` becomes `provisioned`, and `PAY_PER_REQUEST` becomes
  `pay_per_request`.
- `tableClass` maps the model's `TableClass` enum to extension-owned lowercase
  values: `STANDARD` becomes `standard`, and `STANDARD_INFREQUENT_ACCESS` becomes
  `standard_infrequent_access`.
- `viewType` maps the model's `StreamViewType` enum to extension-owned lowercase
  values: `KEYS_ONLY` becomes `keys_only`, `NEW_IMAGE` becomes `new_image`,
  `OLD_IMAGE` becomes `old_image`, and `NEW_AND_OLD_IMAGES` becomes
  `new_and_old_images`.
- `operations` is required, non-empty and unique. Each entry names one DynamoDB
  or DynamoDB Streams operation from the list for that interface type. Patterns
  are not allowed.

Billing mode, table class and stream view type may not be inferable from static
SDK analysis. A workload or platform declaration can state them explicitly.
Profilers should emit only values that the source proves.

## Excluded from this first release

The following are deliberately outside `0.1.0`:

- Table identity and key configuration: attribute definitions, key schema, local
  and global secondary indexes, and key attribute names. These are table design
  details that the platform or an application manifest supplies; they are not
  introduced without a concrete adapter decision.
- Capacity numbers and auto scaling policies, warm throughput and on-demand
  throughput limits. `billingMode` declares the mode only.
- Encryption mode, KMS keys, deletion protection, point-in-time recovery
  enablement, Time to Live attribute names, tags, access policy statements and
  Contributor Insights mode as declarative settings. The operations that change
  these settings (`UpdateContinuousBackups`, `UpdateTimeToLive`, `TagResource`,
  `PutResourcePolicy` and others) are in the vocabulary as operations. A later
  additive release can add configuration fields once each field's adapter
  decision and schema are agreed.
- Concrete resource names beyond `tableName`: table, backup, export, import,
  stream and bulk-operation ARNs; AWS account, Region, endpoint, credentials and
  environment-variable names. The platform supplies these.
- Request parameters and payload data: item attributes, key values, conditions,
  expressions, expression attribute names and values, consumed-capacity options,
  stream shard iterators, S3 bucket names and KMS key IDs passed at call time.
  These belong to the workload's requests, not to the Condition.
- Cross-service resources referenced by DynamoDB operations. Export and import
  operations target S3 buckets, Kinesis streaming destinations target Kinesis data
  streams, and encryption can use KMS keys. This extension lists only the
  DynamoDB operations; those other resources need their own extension vocabulary
  before a Condition can declare a requirement on them.

## Platform decisions and composition

The platform selects the table, applies authorization, configures the stream and
meets the declared `tableName`, `billingMode`, `tableClass` and `viewType`. It may
add its own controls. When a platform policy conflicts with an explicit
requirement, the adapter reports the Condition as unfulfilled.

One workload can use several Conditions of this kind. A service that writes to a
table and consumes its change stream declares one `table` Condition and one
`stream` Condition. A workload that reads from one table and writes to another
declares one `table` Condition per table.

## Versioning and follow-up candidates

`0.1.0` is the first release and is immutable once referenced. Additive changes,
such as new operations or new optional fields, produce a new minor release; a
meaning-changing removal or reclassification produces a new major release.

Follow-up candidates, each needing maintainer agreement first:

- Add declarative table settings (for example deletion protection,
  point-in-time recovery, encryption, tags) to the `table` interface.
- Allow configuration-only `table` Conditions without `operations`, if
  maintainers want that pattern here as in SQS.
- Add an `aws-model.yaml` configuration and watcher matrix entry so the daily
  AWS model check tracks operation drift automatically. The watcher currently
  accepts one model path and one service shape per kind, while DynamoDB spans two
  models; that needs a decision with the maintainers.
