# HawDB 0.54.0 upgrade

Validated on macOS (arm64) on 2026-12-23. Windows and Linux have not been run yet.

## Changes

- Pin HawDB to 0.54.0 (from 0.41.0); `HAWDB_VERSION` follows the pin.
- **No graph written by KhonsuGraph v0.4.0 or earlier opens.** The persistent
  format version went from 8 to 9 in HawDB 0.42 and to 10 in 0.46, which reads
  no older graph. Such a graph reports `old_format`, now worded "before 0.46",
  and `khonsu graph rebuild` makes it again from its data sources; anything
  written by hand rather than synced is lost. Opening one changes none of its
  files; the engine only adds empty lock files.
- HawDB ships no Zstd since 0.47: without a codec from its host, no graph can be
  created or opened. `khonsu-core::compression` gives it one. It is HawDB's own
  adapter for its language bindings, which is not published as a crate, so
  compare it with `bindings/compression-zstd` at each upgrade. It takes Zstd
  1.5.7 and 1.6.0 only; the window's native module pins the crates, as nsh
  resolves them without `Cargo.lock`.
- One Cypher `CREATE` takes several patterns, written together or not at all.

## Validation

```sh
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

- `crates/khonsu-cli/tests/fixtures/graph-hawdb-0.54.0.zip` added. The 0.34.0,
  0.39.0 and 0.41.0 snapshots now check that an old graph is refused and kept.
- `examples/aws/golden.json` unchanged: the offline investigation gives the same
  answers and fingerprint.
