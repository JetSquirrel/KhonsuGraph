# HawDB 0.58.0 upgrade

Validated on Windows (x86_64) on 2026-12-31. macOS and Linux are validated in CI.

## Changes

- Pin HawDB to 0.58.0 (from 0.54.0); `HAWDB_VERSION` follows the pin.
- **Graphs written by HawDB 0.54.0 keep opening and writing (one-way format
  bump).** Persistent format version moved from 10 (`hawdb-storage-v3`) to 11
  (`hawdb-storage-v4`): HawDB 0.58.0 remains backward-compatible with v1–v3
  manifests, so `graph-hawdb-0.54.0.zip` still yields the golden answers,
  schema, AWS exposure report and investigation fingerprint, and accepts new
  writes. Compatibility is one-way — earlier HawDB builds (such as 0.54.0)
  refuse v4 manifests written by 0.58.0 with `UnsupportedStorageFormat`.
  Pre-0.46 graphs (`0.34.0`, `0.39.0`, `0.41.0`) continue to fail with
  `old_format` ("before 0.46") and remain untouched on disk.
- `khonsu-core::compression` (`ZstdBackend`) needed no code changes: HawDB
  0.58.0 keeps the same `CompressionBackend` / `CompressionEncoder` /
  `CompressionDecoder` traits and Zstd 1.5.7 / 1.6.0 bounds (`zstd = "=0.14.3"`).
- Cypher now accepts general path variables and multi-type variable-length
  patterns (`MATCH p = (a:Service)-[:DEPENDS_ON|RUNS*..6]->(b) RETURN p`).
  `crates/khonsu-cli/tests/templates.rs` updated its unsupported-query step to
  use `UNION`, which HawDB 0.58.0 still rejects.
- No KhonsuGraph API or MSRV (`1.97.1`) changes were required.

## Validation

```sh
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

- `crates/khonsu-cli/tests/fixtures/graph-hawdb-0.58.0.zip` added alongside
  `graph-hawdb-0.54.0.zip`; both pass the upgrade gate.
- `examples/aws/golden.json` unchanged: the offline investigation gives the same
  answers and fingerprint.
