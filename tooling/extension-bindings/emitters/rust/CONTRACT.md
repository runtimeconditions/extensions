# Rust emitter contract

This records the Rust target, layout, naming, and diagnostic decisions. The Rust
emitter is an external emitter: it is run by `ci/generate-rust.py`, not by the
orchestrator, and has `emit`, `verify`, and `api` commands.

## Target configuration

The target uses `runtimeconditions.io/rust-package-target/v1alpha1` and
`RuntimeConditionsRustPackageTarget`. Its shape is `package-target.schema.yaml`;
schema failures are reported field by field.

- `crateName` is the catalog `coordinate`, for example `runtimeconditions-aws-s3`.
  `libName` is the catalog `name`. It must equal `crateName` with `-` replaced
  by `_` and must not be a Rust keyword.
- `sourceDirectory` is exactly `bindings/<packageKey>/rust`.
- `minimumRustVersion` is at least `1.85`, the first release with edition 2024.
  `generate-rust.py` passes `1.85`, and it becomes `rust-version`.
- `publicationMode` is `github-tag` (`publish = false`) or `registry`
  (`publish = ["<registryId>"]`, and `registryId` is required).
- `dependencies` lists exactly the root extension's direct dependencies, each with
  `crateName`, `libName`, and `version`. A dependency is written as
  `"^<version>"` unless the target gives a `versionRange`.
- `emitterSha256` is required to emit and is written to the binding manifest.

## Generated crate

```text
<new output directory>/
  Cargo.toml                         from templates/Cargo.toml.tmpl
  README.md                          only when the root extension has a description
  src/lib.rs                         crate docs, mod bindings, pub use bindings::*
  src/bindings.rs                    every generated item
  runtimeconditions/runtimeconditions.bindings.yaml
```

Generated crates use edition 2024 and depend only on provider binding crates. An
object is a struct with `pub` fields, and an optional field is `Option<T>`. Arrays
and maps are newtypes over `Vec` and `BTreeMap`. Unions are enums with
`Variant<n>` payloads, closed string domains are enums with `value()`, `any` is
`JsonValue`, and a reference cycle is broken with `Box`. Each owned kind has a
declaration function and a marker trait `<Kind>Field` with the method
`rc_marker_<16 hex>`. Imported declarations are re-exported from the direct
dependency that reaches their owner. The text is written in the `rustfmt` style
edition 2024 layout. `verify` compares `Cargo.toml`, the manifest, and the
public API read with `syn`. `generate-rust.py` then adds the model, the extension
definition, and two file manifests without changing emitter output.

## Naming

Names come from exact source names, split into words.
Types, enum members, and marker traits are UpperCamelCase. Fields and
declaration functions are snake_case. A leading digit gains `X` or `x_`. A
keyword becomes a raw identifier (`r#type`), and `crate`, `self`, `super`, and
`Self` gain `_`. The Rust 2024 prelude, `Debug`, `Hash`, `BTreeMap`,
`Declaration`, and `JsonValue` are reserved. Collisions are resolved by adding
parent names, nearest first, and a fixed or reserved
name is never renamed.

## Diagnostics

Codes use the `RCR` prefix with the shared numbering of `RCT` and `RCJ`:

| Code | Category | Meaning |
| --- | --- | --- |
| `RCR1001`, `RCR1002` | `input` | unreadable or oversized YAML; YAML profile or limit failure |
| `RCR1003`, `RCR1004`, `RCR1005` | `model` | model schema failure or model and plan differ; unsupported `apiVersion`; unsupported `kind` |
| `RCR1006`, `RCR1007`, `RCR1008`, `RCR1009` | `package-config` | invalid target field; source directory; minimum Rust version; root or dependency set differs from the model |
| `RCR1010`, `RCR1011`, `RCR1012` | `model` | unknown structural node; closure or ownership; shape, domain, or reference |
| `RCR2000`, `RCR2001` | `rust-naming` | no identifier can be derived; symbol collision or reserved name |
| `RCR3001`, `RCR3002` | `output` | output directory not new or empty; cannot inspect or write it |
| `RCR4001` | `toolchain` | a template cannot be read or a placeholder has no value |
