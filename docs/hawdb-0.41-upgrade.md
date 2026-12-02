# HawDB 0.41.0 upgrade

Validated on Windows on 2026-12-02.

## Changes

- Pin HawDB to 0.41.0 (from 0.39.0); `HAWDB_VERSION` follows the pin automatically via `crates/khonsu-core/build.rs`.
- Persistent storage format version 2 (introduced in 0.31) is unchanged across 0.34.0, 0.39.0 and 0.41.0: graphs written by 0.34.0 and 0.39.0 open with identical schemas, query answers and content fingerprints, and accept writes.
- Encapsulate `hawdb::Value` completely inside `khonsu-core::engine`: `result`, `schema`, `explore`, `investigation`, `plugin_analysis` and `merge` now operate on `serde_json::Value` and `engine::PropValue` without importing `hawdb`.

## Validation

```sh
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

- `app/tests/fixtures/graph-hawdb-0.41.0.zip` added alongside the 0.34.0 and 0.39.0 snapshots.
- `examples/aws/golden.json` unchanged: the offline investigation gives the same answers and fingerprint.
