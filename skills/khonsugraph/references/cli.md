# khonsu CLI reference

Every command prints exactly one JSON object on stdout (`--pretty` indents it). Progress of a sync goes to stderr as JSON lines. On failure the object is `{"error": {"kind", "message", "detail"?}}` and the exit status is 1, 2 for a usage or spec mistake, or 4 (kind `needs_confirmation`) for something only a person may do: approving a plugin. `detail.done` then holds what was done without it, such as the install.

## Graph

```bash
khonsu graph init DIR                             # a new, empty graph
khonsu graph rebuild --db DIR [--quiet]           # an old-format graph (kind old_format), again from its data sources
khonsu schema --db DIR                            # labels, types, properties, tables
khonsu query  --db DIR --cypher "MATCH (n:Host) RETURN n LIMIT 20"
khonsu query  --db DIR --sql "SELECT * FROM assets LIMIT 20"
khonsu query  --db DIR --file query.cypher        # .sql files run as SQL; - is stdin
khonsu query  --db DIR --cypher "MATCH (n:Host) WHERE n.name = \$name RETURN n" -p name=web-1
khonsu query  --db DIR --write --cypher "CREATE (:Note {text: 'checked'})"
khonsu graph explain --db DIR --cypher "MATCH (n:Host) RETURN n"
```

`--db` defaults to `$KHONSU_DB`, then the graph last opened in the app. Graphs open read-only; `--write` opens for writing and takes KhonsuGraph's writer lock. A statement that writes with `--write` is appended to `writes.jsonl` in the config folder (when, graph, statement with key material masked, the agent when one is detected, `via`), because nothing written by hand is in a data source and `graph rebuild` does not carry it over. `-p name=value` parameters are parsed as JSON when they parse (`-p n=3` is a number, `-p ids='["a","b"]'` a list), else text; SQL parameters are positional (`-p 1=web` for `$1`).

### query output

```json
{
  "columns": ["h", "r", "s"],
  "rows": [[{"_id": 1, "labels": ["Host"], "name": "web-1"}, {"_id": 7, "type": "RUNS", "source_id": 1, "target_id": 6}, {"_id": 6, "labels": ["Service"], "name": "storefront"}]],
  "row_count": 14,
  "truncated": false,
  "elapsed_ms": 3,
  "graph": {"nodes": [{"id": 1, "labels": ["Host"], "properties": {"name": "web-1"}}], "edges": [{"id": 7, "source": 1, "target": 6, "rel_type": "RUNS", "properties": {}}]}
}
```

`--max-rows N` (default 200) keeps the first N rows; `row_count` is what the graph returned and `truncated` says whether rows were dropped. `graph` is present when any cell holds a node or relationship. Errors carry `detail.line` and `detail.column` when HawDB names a position. `"via_window": true` means the window, which holds the graph, ran the query.

### schema output

`{node_count, relationship_count, labels: [{name, count, properties}], relationship_types: [{name, count, properties, patterns: [[source, target]]}], tables: [{name, columns}]}`. Counts are exact; properties come from HawDB's statistics.

## Explore

```sh
khonsu graph explore --db graphs/aws --from shop/cidr:internet --to shop/123456789012:us-east-1:i-web1 --type ROUTES_TO,FORWARDS_TO
```

| Option | Meaning | Default |
|---|---|---|
| `--from NODE` | A start: a `khonsu_id` or a numeric ID. Repeat for several | Required |
| `--to NODE` | Report a fewest-hops `path` to this node among what was found | None |
| `--direction out\|in\|both` | Along the arrows, against them, or both | `out` |
| `--type A,B` | Follow only these relationship types | Every type |
| `--max-hops N` | Steps from a start, at most 16 | 3 |
| `--max-nodes N` | Nodes returned, starts included, at most 2,000 | 200 |
| `--max-edges N` | Relationships returned, at most 5,000 | 500 |

The output holds `complete`, `limits` (`hops`, `nodes`, `edges`), `depth_reached`, `starts`, `missing_starts`, `hops` (`depth`, `from`, `to`, `edge`, `rel_type`, `along`, `text`), `graph` and, with `--to`, `path` (`to`, `found`, `hops`). A value above a ceiling is refused, not lowered.

## Links between sources

```sh
khonsu graph link preview --db graphs/case --file same-ip.json   # writes nothing
khonsu graph link add --db graphs/case --file same-ip.json       # saves the rule and links; --force replaces a rule
khonsu graph link list --db graphs/case
khonsu graph link remove same-ip --db graphs/case                # the rule and its links
```

```json
{"id": "same-ip", "from": {"label": "IP", "property": "name"}, "to": {"label": "IP", "property": "name"},
 "compare": "ip", "sources": ["firewall", "endpoint"]}
```

`from` and `to` may be different labels; `relationship` is `SAME_AS` unless given; `compare` is `exact` (the default), `ignore_case` or `ip`; `sources` names two or more of the graph's sources. `preview` gives `links`, a `sample` with the evidence for each, and `skipped` by reason: `empty`, `not_text`, `not_an_address`, `local_address` (loopback, link-local), `shared_by_too_many` (over 20 records). A sync's report has the same per rule under `links`. Errors: `rule` (the file or a source is wrong), `exists`, `not_found`, `locked` (close the graph in the window first).

## Evidence

```sh
khonsu graph evidence --db graphs/aws --node shop/123456789012:us-east-1:i-web1
```

`--node` and `--rel` each take a `khonsu_id` or a numeric ID and can be repeated. The output is `{"evidence": [...]}`, in the order: nodes, then relationships. A record that is not there exits 1 with kind `not_found`, and naming no record exits 2.

| Field | Meaning |
|---|---|
| `evidence_id` | `node:<khonsu_id>` or `rel:<khonsu_id>`; `node-internal:<id>` when `stable` is false |
| `kind`, `internal_id`, `types` | What it is: labels, or the relationship type |
| `from`, `to` | A relationship's ends, by evidence ID |
| `source`, `plugin` | What wrote it |
| `record_written_at` | When it last changed, in Unix seconds; can predate the last sync |
| `source_last_successful_sync` | From the source's settings; unknown when its last sync failed |
| `source_snapshot` | The source's last run when it was complete; unknown otherwise |
| `source_coverage` | The source's last sync: `run_id`, `status` (`complete`, `partial`, `failed`, `cancelled`) and any `gaps`. Unknown when the source isn't configured or predates runs |
| `rule_id` | Unknown on a record; known on a finding's `path` |
| `assertion` | `explicit` (a source reported it), `derived`, or `unknown` |
| `properties`, `redacted` | Its own properties, and the names masked as possible secrets |

## Plugin analyses

```sh
khonsu plugin describe aws                                # `analyses` lists what it offers
khonsu plugin analyze aws exposure --db graphs/aws --verdict potential-exposure --pretty
```

`--resource ID` takes a `khonsu_id`, `--verdict` takes one of the analysis's verdicts, and `--max-findings` defaults to 200. The top level has `plugin`, `analysis`, `title`, `claim`, `order`, `verdicts`, `rules`, `subjects`, `summary` (counts before any narrowing), `complete` and `truncated` (findings cut by `--max-findings`). When `complete` is false, a missing finding means nothing. Fails with kind `plugin` when the plugin isn't approved, offers no such analysis, or gives an answer that doesn't match the graph. AWS's `exposure` has the verdicts `potential_exposure`, `insufficient_data` and `not_indicated`.

| Finding field | Meaning |
|---|---|
| `finding_id`, `rule_id` | Stable for the same rule and records |
| `verdict` | One the analysis declares. On AWS `exposure`, none means reachable or safe |
| `resource`, `resource_name` | The node it is about |
| `conditions[]` | `id`, `statement`, `status` (`met`, `not_met`, `unknown`), `detail`, and `fields[]` with `record`, `field`, `source_field`, `value` |
| `unknowns`, `assumptions` | What could not be evaluated, and what the rule does not read |
| `path` | The candidate path as a derived evidence record, or null when its records do not exist |
| `path_refs` | That path as stable references: `edge` and `along` for each hop |
| `walk` | `from`, `to`, `direction`, `types`, `max_hops` for `khonsu graph explore`, or null |
| `depends_on` | The finding a lateral step rests on |
| `incomplete_sources` | Sources behind it whose last sync wasn't complete. A verdict that would be `not_indicated` becomes `insufficient_data` |
| `contributing`, `evidence` | Evidence IDs of every record used, and those records |

See the AWS plugin's README (https://github.com/JetSquirrel/khonsugraph-marketplace/tree/main/plugins/aws/README.md) for the rules and a walkthrough.

## Saved investigations

```sh
khonsu investigate save web.investigation --db graphs/aws --from shop/cidr:internet --to shop/123456789012:us-east-1:i-web1 --type ROUTES_TO,FORWARDS_TO
khonsu investigate save finding.investigation --db graphs/aws --path-refs "$PATH_REFS_FROM_A_FINDING"
khonsu investigate reopen web.investigation
```

`save` takes `explore`'s filters, plus `--name`, `--cypher` or `--sql` (saved as typed), `--page` and `--force`. It writes nothing to the graph, and an existing file exits 1 with kind `exists` without `--force`. `reopen` takes `-d` to use another graph.

| Reopen field | Meaning |
|---|---|
| `graph_state` | `unchanged`, `changed`, or `not_compared` when the graph is too large to hash and the counts agree |
| `differences` | What changed, in words. Not exhaustive |
| `missing_seeds`, `target_missing` | Saved records that are not in the graph now |
| `unsure` | Records found by an internal ID on a changed graph, which may now be something else |
| `incomplete_sources` | Sources whose last sync wasn't complete, in words |
| `walk`, `path` | The walk run again now, and the path to the saved node |
| `path_same` | Whether the path rests on the saved records; null when none was saved |
| `saved_walk`, `query`, `page` | The saved filters, query and page. A saved query is returned, not run |

Errors have kind `graph_missing`, `not_found`, `invalid` or `too_new`. See `docs/investigations.md`.

## Templates

```sh
khonsu investigate template list                  # your templates folder and each plugin's; --dir adds a folder
khonsu investigate template check TEMPLATE --db DIR  # is the file usable, does the graph hold what it needs, may its plugins run
khonsu investigate template run TEMPLATE --db DIR -p name=value --report FILE.report.json --snapshot FILE.snapshot.json
```

`TEMPLATE` is a file or an ID from `list` (`blast-radius` in `examples/sre`, `aws.exposure` with the AWS plugin). `run` takes `--max-findings` (200), `--timeout` seconds (300; stops further steps from starting) and `--force` to replace the report and snapshot files. It opens the graph read-only and runs queries in read transactions: a template cannot write.

`check` gives `{file, valid, template: {id, revision, name, question, claim, digest, requires, plugins, parameters, steps}, plugins: [{plugin, ready, reason?}], graph: {path, supported, missing}, ready}`.

| Run field | Meaning |
|---|---|
| `complete`, `gaps` | False, with reasons in words, when a step failed or was cancelled, a cap was reached, findings were cut, or a source's last sync wasn't complete. A missing finding then means nothing |
| `failed`, `cancelled` | Steps that could not run (exit 1 when any), and whether the run was stopped |
| `steps` | `{id, kind, title, status: ok\|failed\|cancelled, caps, limits, findings, error: {kind, message}?, warnings?, started_at, elapsed_ms}` |
| `template`, `parameters`, `fingerprint`, `sources` | What ran, with what, on what the graph held, and each source's last sync |
| `summary`, `max_findings`, `truncated` | Findings by step, the cap, and how many it left out |
| `findings` | `{finding_id, step, rule_id, verdict, class: observation\|derived, resource, resource_name, summary, values?, path?: {evidence_id, derivation, confidence, claim, hops, supporting, refs}, conditions?, unknowns?, assumptions?, evidence_ids}`. `verdict`, `resource` and `resource_name` are `{"status":"known","value":…}` or `{"status":"unknown"}` |
| `evidence` | Every record a finding cites, as `khonsu graph evidence` gives it |
| `report` | With `--report`: `{saved, result_id, digest, snapshot}` |

Errors: `unsupported_source` (the graph lacks `detail.missing`; nothing ran), `not_found` (no such template, or a node parameter names no node), `invalid` or `too_new` (the template file), `exists` (a report or snapshot file, without `--force`), and exit 2 with kind `usage` for a missing, unknown or mistyped parameter. A step's own failure is in `steps[].error` (`read_only` for a query that writes, `parse` or `semantic` for one HawDB cannot run, `plugin` for an analysis). See `docs/templates.md`.

## Reports

```sh
khonsu investigate report verify FILE.report.json  # digest, result ID, cited records; exit 1 with error envelope and `detail.problems` when it fails
khonsu investigate report export FILE.report.json --markdown FILE.md
khonsu investigate report export FILE.report.json --investigation F.investigation --finding FINDING_ID  # then: khonsu open F.investigation
khonsu investigate report replay FILE.report.json  # -d for another graph, -p to change or re-give a parameter
```

A report is `{format: "khonsu-report", version, result_id, created_at, created_by, template, run, snapshot?, digest}`. `result_id` is the same for the same template, parameters and graph contents.

`replay` gives `{graph_state, differences, saved_result_id, result_id, same, unchanged, added, removed, run, verified, problems}` and does not change the report. `--investigation` fails with kind `invalid` for a finding with no path. See `docs/reports.md`.

## Snapshots and diff

```sh
khonsu graph snapshot save monday.snapshot.json --db graphs/aws
khonsu graph snapshot diff monday.snapshot.json tuesday.snapshot.json
khonsu graph snapshot check monday.snapshot.json --db graphs/aws
```

`diff` gives `nodes` and `relationships`, each with `added`, `removed`, `not_seen` and `changed`, plus `node_counts`, `relationship_counts`, `truncated` (cut by `--max-changes`, 1,000 by default) and `warnings`. `removed` means the later snapshot's source was read completely; `not_seen` means it may still exist, so never report that as deleted. `check` gives `graph_state` and `differences`. A graph over 200,000 nodes or relationships fails with kind `too_large`. See `docs/snapshots.md`.

## Ontology

```bash
khonsu graph ontology describe [--brief] [--concept NAME] [-d DIR] [--ontology PATH]  # concepts, relationships; with -d: mapped, unmapped, mapped_but_absent
khonsu graph ontology resolve WORD... [--ontology PATH]                          # {words: [{word, matches, labels, types} | {word, matches: [], suggestions}]}
khonsu graph ontology check -d DIR --entities a,b,c [--ontology PATH]            # coverage; exit 3, kind not_investigable, when a term is missing
khonsu graph ontology path --from C --to C [--max-hops 4] [-d DIR] [--ontology PATH]  # declared routes; with -d graph.paths[].pattern for MATCH
khonsu query -d DIR --semantic --cypher "MATCH (d:Device)<-[:runs_on]-(p:Process) RETURN d, p"   # concepts and relationships become the graph's labels and types; result has `semantic`
khonsu query -d DIR --validate-only --cypher "..."                                # check labels, types and pattern directions; runs nothing
```

Every answer has `ontology_versions` (`id`, `revision`, `origin`: `builtin`, `user`, `plugin:<id>`, `path`) and, when a file was left out, `problems`. A match is `{kind: concept|relationship, name, via: name|synonym|label:<L>|type:<T>, status}`. `check` gives `coverage: {terms: [{term, matches, found: [{kind, name, count}], missing?, suggestions?}], covered, total, drafts}` and `investigable`; `missing` is `unknown_term`, `no_mapping` or `not_in_graph`. `path` gives `declared` and `graph.paths` as `[{steps: [{from, via, to, reverse, means?}], pattern?}]`, fewest hops first, at most 20; `--max-hops` is 1 to 8. A concept that doesn't exist exits 1 with kind `not_found` and `detail.suggestions`. `query --semantic` (Cypher only, never with `--write`) adds `semantic: {statement, replacements: [{written, kind, means, became}], drafts, valid, issues, ontology_versions}`, and exits 3 (`not_investigable`, `detail.missing`) for a concept nothing in the graph holds. `--validate-only` prints `{statement, valid, issues}` and runs nothing. An issue is `{severity: error|warning, kind, message, suggestions?}`: errors (`unknown_label`, `unknown_type`, `wrong_direction`, `no_such_pattern`) exit 2 with kind `invalid_query`; warnings (`unbounded`, `cartesian`) do not stop it. See `docs/ontology.md`.

## Graph analysis

HawDB's Cypher has no centrality, communities or weighted shortest paths; `khonsu graph analyze` computes them in memory, after networkx's definitions (results match networkx on the same graph).

```bash
khonsu graph analyze summary     --db DIR                  # size, density, components, clustering, max core, diameter
khonsu graph analyze degree      --db DIR --top 20
khonsu graph analyze pagerank    --db DIR --type TRUSTS    # --alpha 0.85, --weight PROP
khonsu graph analyze betweenness --db DIR --label Service  # --sample K (default: all ≤ 5,000 nodes, else 500)
khonsu graph analyze closeness   --db DIR --type NEXT_TO --undirected
khonsu graph analyze components  --db DIR [--strong]
khonsu graph analyze communities --db DIR                  # Louvain; --resolution 1.0, --seed 42
khonsu graph analyze clustering  --db DIR
khonsu graph analyze kcore       --db DIR
khonsu graph analyze path        --db DIR --from 8 --to 11  # node IDs: RETURN id(n), or _id in a result
khonsu graph analyze pagerank    --db DIR --cypher "MATCH (a:Process)-[r:SPAWNED]->(b:Process) RETURN a, r, b"
khonsu graph analyze similar     --db DIR --node 407       # nodes of the same label that behave like node 407
khonsu graph analyze outliers    --db DIR --label Host     # nodes least like the rest of their label
```

Which graph: the whole graph by default; `--label` keeps nodes with those labels and the relationships between them; `--type` keeps those relationships and (without `--label`) only the nodes they join; `--cypher` analyzes exactly the nodes and relationships a query returns, whole. Relationships are directed unless `--undirected`; clustering, cores and communities always read them both ways. `--weight PROP` reads a numeric relationship property as weight (PageRank) or length (paths, betweenness, closeness); missing is 1.

`similar` and `outliers` compare what nodes do, not how they are placed: each node's relationships are counted by direction, type and the label at the other end (`out:CONNECTED_TO:Ip`, `in:RAN:Host`), and two profiles are `distance` apart by cosine distance over `ln(1 + count)`: 0 for the same mix, 1 for nothing in common. Volume alone does not separate two nodes with the same mix; read the counts. For these two, `--label` does not narrow the graph read (a node's relationships to other labels are what describe it): it chooses who is compared, where `similar` otherwise takes the nodes with `--node`'s label and `outliers` every label. `--type` and `--cypher` narrow what is counted. `--weight` and `--undirected` do nothing here.

### analyze output

`{algorithm, graph: {nodes, relationships, directed, weighted}, load_ms, elapsed_ms, rows, ...}`. Node rows are `{id, labels, name, <score>}`, best first, `--top` of them (`name` is the first of `name`, `title`, `label`, `external_id`, `id`). `degree` adds `in`, `out`, `centrality`; `pagerank` adds `converged`; `betweenness` adds `sampled_sources` (null when exact); `clustering` rows carry `triangles` and `clustering`, plus `average_clustering`. `components` and `communities` rows are groups `{component|community, size, members}` (first 10 members), with `count`, `singletons`, and `modularity` for communities. `path` gives `found`, `hops`, `length` and the path's nodes as `rows`. `similar` gives `reference` (the node, with its whole `profile` as `{feature, count}`), `rows` nearest first as `{id, labels, name, distance, features}` where `features` holds up to five `{feature, node, reference}` counts, `candidates` (nodes compared, all of them scored) and `without_profile` (nodes of that label with no relationships, which cannot be compared); a `--node` with no relationships fails with kind `no_profile`. `outliers` gives `rows` furthest first as `{id, labels, name, distance, group_size, differs}` where `differs` holds `{feature, node, typical}` (`typical` is the mean count in the node's label), `scored`, `without_profile`, and `skipped_groups` for labels with fewer than `min_group` (5) nodes to compare. Both state `measure`, and their `graph` is `{nodes, relationships, features}`. `summary` gives `summary: {nodes, relationships, density, self_loops, weak_components, largest_weak_component, strong_components, isolated_nodes, average_degree, average_clustering, max_core, diameter, diameter_estimated}`.

## Data sources

```bash
khonsu plugin list                                # built-in and installed, with permissions
khonsu plugin describe csv                        # config fields, permissions, output types
khonsu plugin install ./my-plugin --yes           # copy into the user plugin folder; --yes approves its permissions (a person only: an agent gets exit 4)
khonsu plugin search sql                          # what the marketplaces offer, and what is installed or out of date
khonsu plugin install sql --yes                   # by name from a marketplace (sql@official to say which), hash-checked
khonsu plugin update [ID] [--dry-run] [--yes]     # bring marketplace plugins up to date; an updated one needs approval again
khonsu plugin approve ID                          # a person only: run by an agent it approves nothing and exits 4
khonsu plugin marketplace list | add LOCATION [--name N] | remove NAME | restore
khonsu plugin pack DIR [-o OUT] [--target T] [--bin FILE]        # <id>-<version>-<target>.zip and its SHA-256
khonsu plugin publish DIR --to FOLDER [--bin FILE] [--base-url URL]  # pack into a marketplace folder and list it
khonsu source add --db DIR --plugin csv --name "Lab" \
  -c node_file=hosts.csv -c node_label=Host -c node_id_column=id \
  -c edge_file=deps.csv -c edge_type=DEPENDS_ON -c edge_source_column=source -c edge_target_column=target --test
khonsu source list
khonsu plugin sync --source lab --dry-run         # counts and samples, writes nothing
khonsu plugin sync --source lab                   # full sync; --incremental when the plugin supports it
khonsu plugin sync --source lab --append          # add and update only; nothing the files no longer have is removed
khonsu plugin sync --source lab --db DIR --quiet  # --db must be the source's graph; no progress lines on stderr
                                                  # with the graph open in the window, the window syncs ("via_window": true) and reruns its pages
khonsu source remove lab
```

One CSV file of mixed labels or types needs no JSON: `-c node_label_column=kind` or `-c edge_type_column=type` take each row's label or type from that column. The CSV plugin also takes `nodes` and `edges` as JSON lists of tables: `-c 'nodes=[{"path":"/data/assets.csv","label_column":"kind","id_column":"id"}]' -c 'edges=[{"path":"/data/links.csv","type_column":"type","source_column":"source","target_column":"target","id_column":"id"}]'`. Paths in these lists must be absolute: the plugin runs in its own folder and only `node_file`/`edge_file` are made absolute for you. Other columns become properties, or only a table's `"columns": [...]`; numbers and true/false are typed (`-c infer_types=false` keeps text), and cells in `null_values` (default `NA`, `N/A`, `NULL`, `null`, `NaN`; `-c 'null_values=[]'` keeps them) leave the property out. An `id_column`, `source_column` or `target_column` can be a list joined with `:` into a composite key, and a node table may repeat IDs, so one fact table yields its entities: `{"path":"player_play.csv","label":"Play","id_column":["game_id","play_id"],"columns":["quarter","down"]}` plus the edge `{"path":"player_play.csv","rel_type":"ON_PLAY","source_column":"nfl_id","target_column":["game_id","play_id"]}`. An edge table makes its own endpoint nodes when an end has a label: `{"path":"/data/hits.csv","rel_type":"REQUESTED","source_column":"host","target_column":"path","source_label":"Host","source_columns":["zone"],"target_label_column":"kind","columns":["count","status","confidence"]}` gives each distinct `host` a Host node (properties: `host`, `zone`) and each `path` a node labeled by `kind`; a node a node table also has keeps that table's label and properties. Without an `id_column`, a relationship's ID is `<file>:<source>-[<TYPE>]-><target>` (`#2`, `#3` on repeats), so adding or removing rows leaves the others' IDs alone — set `id_column` when the same pair can mean different things. A sync report: `{source, mode, received_nodes, received_edges, merge: {nodes_written, edges_written, unchanged_nodes, unchanged_edges, duplicate_nodes, duplicate_edges, skipped_edges, stale_nodes_removed, stale_edges_removed, properties_removed, warnings}, elapsed_ms}`. Every synced element carries `khonsu_id`, `khonsu_source`, `khonsu_plugin`, `khonsu_synced_at` and `khonsu_hash`, and a node also `khonsu_keys`, the properties its source wrote. A property the source stops sending (a deleted CSV column) is taken off the node at the next sync and counted in `properties_removed`; a property written by hand is not the source's and stays. An unchanged record is not written again, so `nodes_written` and `edges_written` count changes; `unchanged_nodes` and `unchanged_edges` count the rest.

The AWS plugin reads an account through the `aws` CLI with read-only calls: `-c profile=readonly -c regions=us-east-1,eu-west-1` (or keys stored as secrets: `access_key_id`, `secret_access_key`, `session_token`). Labels: Account, Region, Vpc, Subnet, SecurityGroup, Cidr, Instance, InternetGateway, LoadBalancer, TargetGroup, Role. Relationships: `(Cidr)-[:ALLOWS {protocol, ports}]->(SecurityGroup)`, `(SecurityGroup)-[:ALLOWS]->(SecurityGroup)`, `(Instance)-[:PROTECTED_BY]->(SecurityGroup)`, `(Instance)-[:IN_SUBNET]->(Subnet)-[:IN_VPC]->(Vpc)-[:IN_REGION]->(Region)`, `(Instance)-[:ASSUMES]->(Role)`, `(Cidr)-[:ROUTES_TO]->(LoadBalancer)-[:FORWARDS_TO]->(TargetGroup)-[:ROUTES_TO {health}]->(Instance)`, `(Account)-[:OWNS]->(...)`. The internet is the Cidr node with `cidr = '0.0.0.0/0'`. Ask the person before syncing a real account; `-c fixture_dir=...` reads saved `aws --output json` responses instead.

The Neo4j plugin copies a database over its HTTP API, including one Cartography fills: `-c url=http://127.0.0.1:7474 -c database=neo4j -c username=neo4j -c password=...` (the password is stored as a secret), with `-c id_property=id`, `-c exclude_properties=lastupdated,_module_version` and `-c label_priority=AWSPrincipal,...` as its defaults or options. It keeps Neo4j's labels and relationship types, but each node has one label here, usually its rarest, and all of them are in `neo4j_labels`. **A label query can come back empty rather than fail:** when `MATCH (p:AWSPrincipal)` finds nothing, try `MATCH (p) WHERE 'AWSPrincipal' IN p.neo4j_labels`. Queries written for Neo4j may need changes; see the Neo4j plugin's README (https://github.com/JetSquirrel/khonsugraph-marketplace/tree/main/plugins/neo4j/README.md). Install it with `khonsu plugin install neo4j` (and ask the person to approve it).

## Pages and the window

```bash
khonsu page new db.report.json [--output FILE.page]   # a first page for a report, beside it
khonsu page check case.page --db DIR [--summary]
khonsu page comments case.page [--all]
khonsu page comments case.page --reply c1 --text "Sorted by count" [--resolve]
khonsu page comments case.page --add callers --text "Is this the whole chain?"
khonsu page comments case.page --resolve c1 | --reopen c1
khonsu open case.page | DIR [--no-launch]
khonsu open --cypher "MATCH (n) RETURN n LIMIT 50" --run
khonsu open --state [case.page] [--active]
```

`page new` prints `{file, report, findings}` and never writes over a file. `page check` success: `{file, ok, report, warnings: [...], queries: [{name, language, line, rows, columns: [{name, type}], graph?: {nodes, relationships, sampled_rows?}}], filters: [{name, block, column, match, queries}], blocks: [{id, type, lines, query?, ...}]}`. Comments live in `FILE.comments.json` beside the page. `open --state` reports the window's graph and its tabs, including each query tab's text and result summary (columns, counts, first 20 rows, or the error), and each page's blocks, failures and picks.

`page presence` remains available for older clients. Its `delivered` field reports delivery of the message, and the current window no longer shows presence markers.
