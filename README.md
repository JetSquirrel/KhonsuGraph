# KhonsuGraph

A local-first desktop workbench for [HawDB](https://hawdb.ai) graphs: open a
graph, query it in Cypher or PostgreSQL SQL, see nodes and relationships on a
canvas, bring data in through plugins, and review `.page` pages an AI
agent writes from an investigation. Built on HawDB; not an official
HawDB product.

## Layout

| Path | What |
| --- | --- |
| `app/` | The desktop app, on [Native Shell (NSH)](https://nsh.dev): the window in TSX (`App.tsx`, `src/`), [nsh-graph](https://github.com/JetSquirrel/nsh-graph) for the canvas, and its Rust in `ext/khonsugraph-native`, which reaches the graph through `khonsu-core` |
| `crates/khonsu-core` | HawDB access, writer lock, results, schema, plugin host, merge writer, settings |
| `crates/khonsu-page` | `.page` pages, a JSON layout of blocks over a graph and a report: reading, checking, filters, comments, and the window link |
| `crates/khonsu-cli` | `khonsu`, the windowless JSON CLI for agents and scripts; packages ship it beside the window |
| `crates/khonsu-plugin-protocol` | The data-source plugin protocol (JSON lines over stdio); see [docs/plugins.md](docs/plugins.md) to write a plugin in any language |
| `plugins/csv` | The built-in CSV plugin |
| [khonsugraph-marketplace](https://github.com/JetSquirrel/khonsugraph-marketplace) | A separate repository: the official plugins installed by name ([marketplace](docs/marketplace.md)) rather than bundled, such as `sql` (PostgreSQL, MySQL, SQLite), `ducklocal` (Parquet, CSV, DuckDB), `aws` (an AWS account through the `aws` CLI) and `neo4j` (a Neo4j database, such as one [Cartography](https://github.com/cartography-cncf/cartography) fills), with the CI that builds and releases them |
| `skills/khonsugraph` | The agent skill: how to query, write pages and review them with a person |
| `examples/` | Five user-story pages on public datasets, the scripts that build their graphs, an AWS exposure page, a blast-radius investigation template and a Python plugin |

## Build

```sh
cargo build --workspace            # the CLI, the CSV plugin and the window's native module
cargo test --workspace

cd app
nsh run                            # the window, with hot reload (needs nsh: https://nsh.dev/docs/installation)
nsh check                          # builds the native module, then type checks the TSX
./test.sh                          # headless UI tests, with settings and a graph of their own
```

Don't run the UI tests with a bare `nsh test`: `test.sh` points them at an empty
settings directory (`KHONSU_CONFIG_DIR`) and a small graph it makes, so they never
touch your own settings and graphs.

Tests create their graphs in `scratch/tests` (set in `.cargo/config.toml`),
not the system temp directory, because of the Windows drive-root limit below.

## Release builds

| Script | Makes |
| --- | --- |
| `scripts/bundle.sh` | An unsigned `KhonsuGraph.app` to try on a Mac |
| `scripts/package-macos.sh` | The signed, notarized `.dmg` (Developer ID and an App Store Connect key required) |
| `scripts/package-windows.ps1` | A zip of the Windows build (not code-signed) |

The macOS app needs macOS 14 or later (0.4.0 ran on 12): that is what nsh builds the
window for.

`nsh package` builds the window; the scripts put `khonsu` (the CLI) beside it, and
the built-in CSV plugin under `plugins/csv/` (on macOS in `Contents/Resources`),
which is where both look for built-in plugins. From a checkout the CLI is
`cargo run -p khonsu-cli -- query …`. The robot button in the title bar
(Command line & AI) puts `khonsu` on your `PATH` and adds the agent skill to
Claude Code.
Pushing a `v*` tag runs `.github/workflows/release.yml`, which builds the
packages and publishes a GitHub release.

## Graph analysis

`khonsu graph analyze` adds what HawDB's Cypher lacks, after networkx: `summary`,
`degree`, `pagerank`, `betweenness`, `closeness`, `components` (weak or
`--strong`), `communities` (Louvain), `clustering`, `kcore` and shortest
`path`, over the whole graph, `--label`/`--type`, or a `--cypher` subgraph.
Results match networkx on the same graph; on the audit story (5,881
accounts, 35,592 ratings) the summary, components, clustering, cores,
diameter and PageRank equal networkx's exactly.

```sh
khonsu graph analyze summary --db graphs/audit
khonsu graph analyze pagerank --db graphs/audit --type TRUSTS --top 10
khonsu graph analyze communities --db graphs/investigation
```

Two more ask what networkx does not, once one record is known to matter:
`similar --node ID` lists the nodes of the same label whose relationships
look most like that node's, and `outliers` lists the nodes least like the
rest of their label. Both compare what a node does: its relationships
counted by direction, type and the label at the other end. Every candidate
is scored, the same graph gives the same answer, and each row carries the
counts behind its distance.

```sh
khonsu graph analyze similar --db graphs/audit --node 407  # accounts rated the way #472 is
khonsu graph analyze outliers --db graphs/audit --top 10  # accounts unlike the rest
```

## Investigations

`khonsu graph explore` follows relationships from a node within caps, `khonsu
graph evidence` says what supports a record, `khonsu investigate` saves a line of
inquiry and reopens it against the graph as it is now, and `khonsu graph snapshot`
says what changed between two points. See [saved investigations](docs/investigations.md),
[snapshots](docs/snapshots.md) and [what the gates test](docs/investigation-gates.md).
What is kept in the graph and what in files follows two rules; see
[what goes in a graph](docs/graph-contents.md). `khonsu graph ontology` says what a
graph's labels mean, whether a graph can answer a question, and how two
concepts connect in it; see [ontology](docs/ontology.md). `khonsu graph link` joins
records of one thing that several sources report; see
[links between sources](docs/record-links.md).

A template asks a question the same way each time, read-only and within caps,
and a report keeps the answer so a reviewer can check it and run it again:

```sh
khonsu investigate template run examples/sre/blast-radius.template.json --db graphs/infra \
  -p service=infra/svc-db --report db.report.json
khonsu investigate report export db.report.json --markdown db.md
khonsu investigate report replay db.report.json
```

Every finding names the records behind it, the caps that applied and what was
missing. See [templates](docs/templates.md) and [reports](docs/reports.md).

## HawDB 0.54.0 notes

KhonsuGraph pins HawDB to 0.54.0. The tests hold a graph saved by it to a fixed
schema, answers and fingerprint, and check that graphs saved by 0.34.0, 0.39.0
and 0.41.0 are refused and left as they were. See the
[0.54](docs/hawdb-0.54-upgrade.md), [0.41](docs/hawdb-0.41-upgrade.md), [0.34](docs/hawdb-0.34-upgrade.md), [0.27](docs/hawdb-0.27-upgrade.md), [0.24](docs/hawdb-0.24-upgrade.md), [0.22](docs/hawdb-0.22-upgrade.md), [0.19](docs/hawdb-0.19-upgrade.md), [0.15](docs/hawdb-0.15-upgrade.md), [0.12](docs/hawdb-0.12-upgrade.md) and [0.11 validation](docs/hawdb-0.11-upgrade.md)
for earlier database compatibility checks.

- Graphs written before HawDB 0.46, by every KhonsuGraph build up to v0.4.0,
  cannot be read and report `old_format`: 0.46 changed the storage format
  (persistent format version 10) and reads no older graph. `khonsu graph rebuild`
  makes them again from their data sources; anything written by hand rather
  than synced is not carried over.

- One process per graph directory, readers included. While the app has a
  graph open, `khonsu query` (writes too, with `--write`), `schema`,
  `graph explain`, `page check` and `plugin sync` run through the app, which refreshes
  what it shows after a write.
- On Windows, a graph can go anywhere in your user folder. Elsewhere, opening
  one for writing flushes every directory up to the drive root, which needs
  write access to the root itself. Ordinary users cannot write to `C:\`, so a
  path like `C:\graphs` fails; use your user folder or a drive whose root you
  can write to (for example `D:\graphs`). Graphs anywhere can still be opened
  read-only.
- `OPTIONAL MATCH`, scalar `IN` expressions and `json_value()` on JSON text
  are supported. Relationship properties can now be updated with `SET`;
  the importer retains its existing delete/recreate strategy.
- Cypher `sum()`, list functions (`size`, `head`, `range`, indexing, slices)
  and list comprehensions work since 0.21–0.22; `shortestPath`, temporal types
  and `toString`-style conversions by 0.24. Dates and times come back as ISO
  8601 strings. `labels(n)`, `reduce` and string concatenation with `+` work
  by 0.41, and `trim` by 0.54; `keys()`, `properties()`,
  `toLower`/`toUpper`, `UNION` and path variables outside `shortestPath`
  still fail, and SQL still refuses `WHERE true`. So an unpicked page filter
  is `true` in Cypher, and in SQL
  `("col" IS NULL OR "col" IS NOT NULL)` on the column a pick compares:
  true for every row either way, as DuckLocal's `TRUE`.
- HawDB's `LOAD CSV` stays off, so a query or a page cannot read files
  from disk; CSV files come in through a data source.
- SQL numbers are exact decimals since 0.25 (`SELECT 1.5`, `DECIMAL`
  columns and their `sum`); they come back as JSON numbers, or as exact text
  when a double would lose digits. SQL syntax errors give a line and column
  again, worked out from the byte span the new parser reports.
- KhonsuGraph explicitly limits reads to 100,000 result rows, preserving
  its previous behavior after HawDB removed the default row limit in 0.10.
  The result display limit is separate and does not lower execution cost.
- Vector values returned by SQL and Cypher are exposed as JSON number arrays,
  including vector properties inside graph elements.
- A full CSV import of the audit story (5,881 nodes, 35,592 relationships)
  took 47 seconds on 0.15.0 with debug builds on Windows 11; the same import
  took about 13 minutes on 0.8.

## License

Apache-2.0.
