# Investigation reports

A report keeps one [template](templates.md) run in a file, with what a reviewer
needs to check it and run it again. A screenshot or a summary can't be
re-run. This can.

```sh
khonsu investigate template run blast-radius --db graphs/infra -p service=infra/svc-db \
  --report db.report.json --snapshot db.snapshot.json
khonsu investigate report verify db.report.json
khonsu investigate report export db.report.json --markdown db.md
khonsu investigate report replay db.report.json
```

## What is in the file

| Part | Holds |
|---|---|
| `result_id` | The same template, parameters and graph contents give the same ID, whenever and wherever the run was made |
| `template` | The template as it ran, whole, so the run can be made again without its file |
| `run` | The run: parameters, the graph's fingerprint, each source's last sync, steps with their caps and errors, findings, evidence and `gaps` |
| `snapshot` | With `--snapshot`: the ID and file of a snapshot taken with the run, for [saying what changed](snapshots.md) later |
| `digest` | SHA-256 of everything else in the file |

The schema is `khonsu-report` version 1. A later release may add fields; a file
from a later version is refused with kind `too_new`.

Earlier version 1 files can also contain `actions`, `notes`, and `reviews`.
Verification still covers those fields. They remain available in the original JSON.

## Observations and derived findings kept apart

A report keeps two kinds of output apart so every claim can be traced back to
its records:

| What | Where | Who says it |
|---|---|---|
| Observations | `run.evidence`, and findings of class `observation` | A data source |
| Derived findings | Findings of class `derived` | A walk or a rule, from the observations |

The Markdown export has a section for each, followed by the full evidence list.

## Checking it

`khonsu investigate report verify FILE` recomputes the digest, and checks that the template
in the file is the one the run names, that the result ID matches the run, and
that every record a finding cites is in the file. It exits 1 with an error
envelope (`error.kind = "invalid"`, `error.detail.problems` listing what failed)
when any check fails.

The digest catches accidents and careless edits. It is not a signature: whoever
can write the file can write a new digest. To hold someone to a report, keep the
digest somewhere they can't change.

## Running it again

`khonsu investigate report replay FILE` makes the run again, with the saved template and
parameters, and compares finding IDs. `--db` uses another graph; `-p` changes a
parameter, or gives again one the report masked.

| Field | Meaning |
|---|---|
| `graph_state` | `unchanged`, `changed`, or `not_compared` when the graph is too large to hash and the counts agree |
| `differences` | What changed in the graph, in words. Not exhaustive |
| `same` | True when the result ID is the saved one: every finding the same, nothing else about the answer different |
| `unchanged`, `added`, `removed` | Findings in both, only there now, and only in the report |
| `run` | The run just made |

On a graph that holds what it did, `same` is true. When `graph_state` is
`changed`, `added` and `removed` say what that did to the answer, and
`khonsu graph snapshot check` or `graph snapshot diff` against the report's snapshot says
what changed in the data. Replay does not change the report: keep the new run
with `template run --report`.

## Showing a finding in the window

```sh
khonsu investigate report export db.report.json --investigation web.investigation --finding finding:d5d2c110aaa171e6
khonsu open web.investigation
```

This writes the finding's path as a [saved investigation](investigations.md),
which the window opens on the canvas and in Path Explorer. It works for a
finding with a path, which a walk's or a rule's has and a query row hasn't. No
AI service is involved in any of this.

## A page from a report

```sh
khonsu page new db.report.json          # writes db.page beside it
khonsu page check db.page --db graphs/infra
khonsu open db.page
```

A page (`.page`) is JSON that lays out blocks: the report's findings, graphs,
tables, words and next steps. `page new` writes a first one, for an agent or a
person to work on. Its `findings` block reads the report file, so nothing is
retyped, and it says when the run was not complete or the file was changed
after it was written. The report stays the thing to verify and replay.

## What is left out

- **Source configuration and credentials.** The file names sources by ID and
  holds their last sync's ID and status, nothing of how they connect.
- **Secrets in records.** Properties are masked as in `khonsu graph evidence`, by name
  (`password`, `token`, `api_key` and the like) and by shape (AWS access key
  IDs, PEM blocks), and the names are listed in `redacted`. A query row's values
  are masked the same way.
- **Key material in free text.** Error messages have AWS access key IDs and PEM
  blocks masked.
- **Raw payloads.** Only records a finding rests on are kept, not everything a
  step read.

A parameter whose name is a secret's is masked in the file, so `replay` asks
for it again.

## What a report does not do

- It is not a case management system: no assignment, no review state machine,
  no ticket links.
- It does not prove a path can be used. See
  [the gates](investigation-gates.md#known-unsupported-semantics).
- The Markdown is a rendering. The JSON file is what is checked and replayed.
