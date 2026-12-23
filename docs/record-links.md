# Links between sources

Two sources that know the same machine or account each have their own record of it. A
link rule says which values mean the same thing, and keeps those records linked.

## The problem

Every record belongs to one source (`khonsu_id = "<source>/<id>"`), so two sources
that report the same address give two nodes, and a path that crosses from one source
to the other stops there without saying so.

Tried on the OTRF PowerShell remoting recording, where `GruntHTTP.exe` on
WORKSTATION5 connects to 172.18.39.6, which is WORKSTATION6:

| Graph | From the process to the second host |
| --- | --- |
| One source per host | no path; the graph falls into 3 parts |
| The same, with equal addresses linked | a path, if arrows are ignored |
| The same, with each address also linked to its host | a path along the arrows |

The ways around it without a rule don't hold. A source can't link records of other sources (the
edge is skipped). A relationship written by hand is lost when either end is missing
from one full sync, and when the graph is rebuilt.

## What it does

A person or an agent writes a rule once. After every sync, KhonsuGraph links the
records that match it.

```json
{
  "id": "same-ip",
  "from": { "label": "IP", "property": "name" },
  "to": { "label": "IP", "property": "name" },
  "relationship": "SAME_AS",
  "compare": "ip",
  "sources": ["workstation5", "workstation6", "mordordc"]
}
```

- `from` and `to` may differ: an `IP`'s `name` and an `Instance`'s `private_ip`, linked
  as `ADDRESS_OF`.
- `relationship` is `SAME_AS` unless given.
- `compare` is `exact` unless given, `ignore_case` or `ip`. `ip` reads both ends as addresses, so
  two spellings of one IPv6 address match.
- `sources` is required. Naming them says that an equal value means the same thing in
  all of them. Two networks that both use 10.0.0.0/8 don't belong in one rule.

Records are never merged. A rule only adds relationships, and removing it removes them.

## Decisions

1. **Rules live in KhonsuGraph's settings, by graph path, as sources do**
   (`links.json`). They survive a rebuild. In the graph itself they would not.
2. **Links are worked out again after each sync,** and only the differences are written.
   Taking a record away for one sync and bringing it back brings its links back. If
   linking fails, the sync still stands and carries a warning.
3. **A link says why it exists.** It has a stable `khonsu_id`, `khonsu_rule`,
   `confidence: inferred`, and an `evidence` text such as `name = 172.18.39.6 in
   workstation5 and workstation6`. `graph evidence` reports it as `derived`, with its
   rule. It has no `khonsu_source`, since no source said it.
4. **Exact rules need no approval of each link.** Preview shows what a rule would do
   before it is saved. Fuzzy matching would need approval, and is left out.
5. **`explore` follows `SAME_AS` both ways,** whatever the direction asked for. The
   relationship has no direction, but HawDB stores one. In Cypher, write
   `-[:SAME_AS]-`.

## Wrong links

A wrong link is worse than a missing one: it invents a path. So a rule leaves out:

- empty values, and with `ip` also loopback, link-local, multicast and unspecified
  addresses, which mean another machine on each machine;
- a value more than 20 records share, which is likely a gateway or a placeholder;
- pairs from the same source, which had its own chance to say they are the same.

Preview and each sync count the first two, by reason, under `skipped`:

| Reason | Counts |
| --- | --- |
| `empty`, `not_text` | records with nothing to compare, or a list, map or yes/no |
| `not_an_address`, `local_address` | with `ip`, records whose value is no address, or one that every machine has |
| `shared_by_too_many` | values more than 20 records share |

A rule that would make more than 200,000 links makes none, and is refused.

What it can't see: an address that moved to another machine between two sources'
recordings. The evidence text names the sources, so a person can check their times.

## Commands

```sh
khonsu graph link preview --db graphs/case --file same-ip.json   # writes nothing
khonsu graph link add     --db graphs/case --file same-ip.json   # saves the rule and links
khonsu graph link list    --db graphs/case
khonsu graph link remove  --db graphs/case same-ip               # and its links
```

`add` refuses an `id` the graph already has; `--force` replaces that rule. `add` and
`remove` write to the graph, so close it in the window first. A sync through the window
applies the rules like any other. Its report has `links`: for each rule, how many links
it has now, how many were written and removed, and what was skipped.

## How the rest of KhonsuGraph treats a link

- **`graph analyze` leaves links out,** or whatever several sources report would rank
  higher for it. Name the type (`--type SAME_AS`) to count them.
- **`graph snapshot` doesn't keep them.** They follow from the records it does keep, and
  no source could say that one has gone. It counts them by rule, and a diff warns when
  the counts differ.
- **A saved investigation reads as changed** when the links have, since a path may rest
  on them.
- **A relationship written by hand is left alone,** even a `SAME_AS`.

There is no window for rules, no fuzzy matching, no merging of nodes, and no matching on
time. The cap of 20 is a guess that no real data has tested yet.
