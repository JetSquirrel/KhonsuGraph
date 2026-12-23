//! Running a spec: reading it and its report, running its queries, and preparing what each block draws; and the
//! picks that narrow the queries.
//!
//! A filter makes a block pickable: a click on a table row or a graph node picks a
//! value, and every query that reads `$name` re-runs with it — only those, and only when the
//! statement they would run has changed; the picking block's own queries never narrow (see
//! `khonsu_page::filter`).

use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use khonsu_page::filter::Pick;
use khonsu_page::model::{self, Spec};
use khonsu_page::report::{self, ReportView};
use khonsu_page::zone::Zone;
use serde_json::Value as Json;

use super::prepare::{prepare, PreparedBlock, Words};
use crate::query::{ColumnKind, QueryOutcome, QueryResult};

/// One query's result as a run got it. Its `id` is new for every run of the query, so the
/// window can tell a result it already draws from one that came back anew.
#[derive(Debug)]
pub struct Ran {
    pub id: u64,
    pub result: QueryResult,
}

impl Ran {
    pub fn new(result: QueryResult) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), result }
    }
}

impl Borrow<QueryResult> for Arc<Ran> {
    fn borrow(&self) -> &QueryResult {
        &self.result
    }
}

/// Each query's outcome by name, with the statement that ran: a re-run after a pick reuses
/// every query whose statement the pick did not change.
pub type Outcomes = HashMap<String, (String, Result<Arc<Ran>, Words>)>;

/// What each filter has picked, by filter name.
pub type Picks = HashMap<String, Pick>;

/// Everything one run of a page produces.
pub struct Run {
    /// Why nothing could be run: the spec itself did not read, parse or validate.
    pub spec_error: Option<String>,
    pub spec: Option<Arc<Spec>>,
    pub blocks: Vec<PreparedBlock>,
    /// The report the page's `findings` blocks show, or why it does not read; `None` when it names none.
    pub report: Option<Result<ReportView, String>>,
    /// The successful query results by query name, for the blocks that draw them directly.
    pub results: HashMap<String, Arc<Ran>>,
    pub outcomes: Outcomes,
}

/// Read, parse, validate, run, prepare. Blocking — it holds the graph for as long as the
/// queries take. `picks` narrow the queries that read their filters; a query whose statement
/// comes out as `reuse` last ran it keeps that outcome instead of running.
pub fn load(path: &Path, picks: &Picks, reuse: &Outcomes) -> Run {
    let display = path.display().to_string();
    let spec = std::fs::read_to_string(path).map_err(|e| format!("{display}: {e}")).and_then(|source| {
        model::read(&source).map_err(|diagnostics| {
            diagnostics
                .iter()
                .map(|d| format!("{display}:{}: {}", d.at.line, d.message))
                .collect::<Vec<_>>()
                .join("\n")
        })
    });
    let spec = match spec {
        Ok(spec) => spec,
        Err(spec_error) => {
            return Run {
                spec_error: Some(spec_error),
                spec: None,
                blocks: Vec::new(),
                report: None,
                results: HashMap::new(),
                outcomes: HashMap::new(),
            };
        }
    };

    // Every query runs once, however many blocks draw from it, and only after
    // it has been shown to read and nothing else: opening a file someone sent
    // must not be what runs its `DROP` or `COPY … TO`.
    // The check is on the statement as written; the engine refuses a write as well.
    let zone = spec.timezone.as_deref().and_then(Zone::parse);
    let mut outcomes: Outcomes = HashMap::new();
    for query in &spec.queries {
        let sql = match model::writing_keyword(query.language, &query.text) {
            Some(word) => Err(Words::keyed("page.query_writes", &[&query.name, &word])),
            None => Ok(khonsu_page::filter::apply(
                &query.text,
                query.language,
                &picks_for(&spec, query, picks),
                &spec.targets_of(query),
            )),
        };
        let entry = match sql {
            Err(error) => (String::new(), Err(error)),
            Ok(sql) => match reuse.get(&query.name) {
                Some((ran, outcome)) if *ran == sql => (sql, outcome.clone()),
                _ => {
                    let outcome = match crate::query::run(query.language, &sql) {
                        Ok(QueryOutcome::Rows(result)) => Ok(Arc::new(Ran::new(match zone {
                            Some(zone) => in_zone(result, zone, &picked_columns(&spec, &query.name)),
                            None => result,
                        }))),
                        Err(e) => Err(Words::plain(format!("{e:#}"))),
                    };
                    (sql, outcome)
                }
            },
        };
        outcomes.insert(query.name.clone(), entry);
    }

    let report = spec.report.as_deref().map(|file| report::load(path, file).map(|report| report::view(&report)));

    // Reading the page has already said every block's query exists.
    let blocks = spec
        .blocks
        .iter()
        .map(|block| prepare(block, outcomes.get(&block.query).map(|(_, outcome)| outcome)))
        .collect();

    let results = outcomes
        .iter()
        .filter_map(|(name, (_, outcome))| {
            outcome
                .as_ref()
                .ok()
                .map(|result| (name.clone(), result.clone()))
        })
        .collect();

    Run {
        spec_error: None,
        spec: Some(Arc::new(spec)),
        blocks,
        report,
        results,
        outcomes,
    }
}

/// `result` with the times in its time columns moved to `zone`, except in the
/// columns named in `keep`: a filter picks those, and its pick has to match
/// the graph's value as stored. A time that names no offset stays as it is.
pub fn in_zone(mut result: QueryResult, zone: Zone, keep: &[String]) -> QueryResult {
    let columns: Vec<usize> = result
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == ColumnKind::Temporal && !keep.iter().any(|k| k.eq_ignore_ascii_case(&c.name)))
        .map(|(ix, _)| ix)
        .collect();
    for row in &mut result.rows {
        for &ix in &columns {
            if let Some(moved) = row.get(ix).and_then(|cell| zone.convert(cell)) {
                row[ix] = moved;
            }
        }
    }
    result
}

/// The columns of `query` a filter picks on a block that draws it.
pub fn picked_columns(spec: &Spec, query: &str) -> Vec<String> {
    spec.filters
        .iter()
        .filter(|f| spec.blocks.iter().any(|p| p.name == f.block && p.query == query))
        .map(|f| f.column.clone())
        .collect()
}

/// The picks a query sees: each filter it reads that has one — except a
/// filter picked on a block this very query draws, which would otherwise
/// narrow the block down to the one value just clicked.
pub fn picks_for(spec: &Spec, query: &model::Query, picks: &Picks) -> Picks {
    spec.filters_of(query)
        .into_iter()
        .filter(|filter| {
            spec.blocks
                .iter()
                .find(|block| block.name == filter.block)
                .is_none_or(|block| block.query != query.name)
        })
        .filter_map(|filter| {
            let pick = picks.get(&filter.name)?;
            // The column is the spec's as it stands, not as it was clicked.
            Some((
                filter.name.clone(),
                Pick {
                    column: filter.column.clone(),
                    expr: filter.match_expr.clone(),
                    values: pick.values.clone(),
                },
            ))
        })
        .collect()
}

/// Pick `value` for `filter`: one that takes several adds it, or takes it
/// out when it is in already; another replaces its pick, or with `toggle`
/// clears it when `value` is what it has. Whether anything changed.
pub fn pick(picks: &mut Picks, filter: &model::Filter, value: Json, toggle: bool) -> bool {
    if filter.multiple {
        let pick = picks.entry(filter.name.clone()).or_insert_with(|| Pick {
            column: filter.column.clone(),
            expr: filter.match_expr.clone(),
            values: Vec::new(),
        });
        pick.toggle(value);
        if pick.values.is_empty() {
            picks.remove(&filter.name);
        }
        return true;
    }
    let pick = Pick {
        column: filter.column.clone(),
        expr: filter.match_expr.clone(),
        values: vec![value],
    };
    if picks.get(&filter.name) == Some(&pick) {
        if toggle {
            picks.remove(&filter.name);
        }
        toggle
    } else {
        picks.insert(filter.name.clone(), pick);
        true
    }
}

/// Pick, for every filter on `block`, its column's value in `row`. With
/// `toggle`, a pick that is already the one made clears instead. Whether anything changed.
pub fn pick_row(spec: &Spec, picks: &mut Picks, block: &str, result: &QueryResult, row: usize, toggle: bool) -> bool {
    let mut changed = false;
    for filter in spec.filters.iter().filter(|f| f.block == block) {
        let Some(column) = result
            .columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(&filter.column))
        else {
            continue;
        };
        let Some(cell) = result.rows.get(row).and_then(|r| r.get(column)) else {
            continue;
        };
        let numeric = result.columns[column].kind == ColumnKind::Numeric;
        changed |= pick(picks, filter, pick_value(cell, numeric), toggle);
    }
    changed
}

/// A node selected on a `graph` panel: every filter on it picks the
/// node's property named by its `column`; selecting the picked node
/// again clears. Whether anything changed.
pub fn pick_node(spec: &Spec, picks: &mut Picks, block: &str, properties: &serde_json::Map<String, Json>) -> bool {
    let mut changed = false;
    for filter in spec.filters.iter().filter(|f| f.block == block) {
        let Some(value) = properties.get(&filter.column) else {
            continue;
        };
        changed |= pick(picks, filter, value.clone(), true);
    }
    changed
}

/// A picked cell as the value its predicate compares: a number when its
/// column holds numbers, NULL for a cell showing NULL, text otherwise.
pub fn pick_value(cell: &str, numeric: bool) -> Json {
    if cell == "NULL" {
        return Json::Null;
    }
    if numeric {
        if let Ok(n) = cell.parse::<i64>() {
            return Json::from(n);
        }
        if let Some(n) = cell.parse::<f64>().ok().and_then(serde_json::Number::from_f64) {
            return Json::Number(n);
        }
    }
    Json::String(cell.to_string())
}

/// A pick as its chip shows it.
pub fn pick_text(value: &Json) -> String {
    match value {
        Json::Null => "NULL".into(),
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::ColumnMeta;
    use serde_json::json;

    #[test]
    fn times_move_to_the_pages_zone_except_where_a_filter_picks() {
        let column = |name: &str, kind| ColumnMeta { name: name.into(), kind };
        let result = QueryResult {
            columns: vec![column("at", ColumnKind::Temporal), column("seen", ColumnKind::Temporal), column("host", ColumnKind::Text)],
            rows: vec![
                vec!["1970-01-01T02:15:00Z".into(), "1970-01-01T02:15:00Z".into(), "1970-01-01T02:15:00Z".into()],
                vec!["1970-01-01 10:15".into(), "NULL".into(), "web".into()],
            ],
            truncated: false,
            graph: None,
        };
        let zone = Zone::parse("Asia/Hong_Kong").unwrap();
        let moved = in_zone(result, zone, &["SEEN".to_string()]);
        assert_eq!(moved.rows[0], ["1970-01-01 10:15:00", "1970-01-01T02:15:00Z", "1970-01-01T02:15:00Z"]);
        assert_eq!(moved.rows[1], ["1970-01-01 10:15", "NULL", "web"], "a time without an offset stays");
    }

    const BOARD: &str = r#"{
  "format": "khonsu-page", "version": 1,
  "queries": {
    "by_channel": {"cypher": "MATCH (o:Order) RETURN o.channel AS channel, count(o) AS amount ORDER BY channel"},
    "total": {"cypher": "MATCH (o:Order) WHERE $channel RETURN count(o) AS total"},
    "count": {"cypher": "MATCH (o:Order) RETURN count(o) AS n"},
    "orders": {"cypher": "MATCH (o:Order) WHERE $tags RETURN o"}
  },
  "filters": {
    "channel": {"on": "channels", "column": "channel", "match": "o.channel"},
    "tags": {"on": "amounts", "column": "n", "match": "o.amount", "multiple": true}
  },
  "root": {"type": "column", "children": [
    {"type": "table", "id": "channels", "query": "by_channel"},
    {"type": "card", "query": "total"},
    {"type": "card", "query": "count"},
    {"type": "graph", "query": "orders"},
    {"type": "table", "id": "amounts", "query": "count"}
  ]}
}"#;

    fn spec() -> Spec {
        model::read(BOARD).unwrap()
    }

    #[test]
    fn a_click_picks_replaces_toggles_and_gathers() {
        let spec = spec();
        let column = |name: &str, kind| ColumnMeta { name: name.into(), kind };
        let channels = QueryResult {
            columns: vec![column("Channel", ColumnKind::Text), column("amount", ColumnKind::Numeric)],
            rows: vec![vec!["web".into(), "15".into()], vec!["NULL".into(), "1".into()]],
            truncated: false,
            graph: None,
        };
        let mut picks = Picks::new();

        // A row picks its filter's column, whatever the case the query named it in.
        assert!(pick_row(&spec, &mut picks, "channels", &channels, 0, false));
        assert_eq!(picks["channel"].values, [json!("web")]);
        assert_eq!(picks["channel"].expr.as_deref(), Some("o.channel"));
        // The same row again changes nothing, unless the click toggles.
        assert!(!pick_row(&spec, &mut picks, "channels", &channels, 0, false));
        assert!(pick_row(&spec, &mut picks, "channels", &channels, 1, false));
        assert_eq!(picks["channel"].values, [Json::Null], "the grid's NULL is a NULL");
        assert!(pick_row(&spec, &mut picks, "channels", &channels, 1, true));
        assert!(picks.is_empty());
        // A block no filter names picks nothing, and neither does a row that is not there.
        assert!(!pick_row(&spec, &mut picks, "total", &channels, 0, false));
        assert!(!pick_row(&spec, &mut picks, "channels", &channels, 9, false));

        // A filter that takes several gathers them, and lets go of one picked twice.
        let amounts = QueryResult {
            columns: vec![column("n", ColumnKind::Numeric)],
            rows: vec![vec!["10".into()], vec!["2.5".into()]],
            truncated: false,
            graph: None,
        };
        assert!(pick_row(&spec, &mut picks, "amounts", &amounts, 0, false));
        assert!(pick_row(&spec, &mut picks, "amounts", &amounts, 1, false));
        assert_eq!(picks["tags"].values, [json!(10), json!(2.5)], "numbers of a numeric column");
        assert!(pick_row(&spec, &mut picks, "amounts", &amounts, 0, false));
        assert!(pick_row(&spec, &mut picks, "amounts", &amounts, 1, false));
        assert!(picks.is_empty(), "a pick with no values is no pick");
    }

    #[test]
    fn a_node_picks_its_property_and_clears_when_picked_again() {
        let source = r#"{"format": "khonsu-page", "version": 1,
            "queries": {
                "people": {"cypher": "MATCH (p:Person) RETURN p"},
                "jobs": {"cypher": "MATCH (p:Person)-[:WORKS_AT]->(c) WHERE $who RETURN c.name AS company"}
            },
            "filters": {"who": {"on": "people", "column": "name", "match": "p.name"}},
            "root": {"type": "row", "children": [{"type": "graph", "query": "people"}, {"type": "table", "query": "jobs"}]}}"#;
        let spec = model::read(source).unwrap();
        let ada = json!({"name": "Ada", "city": "London"});
        let mut picks = Picks::new();
        assert!(pick_node(&spec, &mut picks, "people", ada.as_object().unwrap()));
        assert_eq!(picks["who"].values, [json!("Ada")]);
        // A node without the property picks nothing.
        assert!(!pick_node(&spec, &mut picks, "people", json!({"city": "Paris"}).as_object().unwrap()));
        assert!(pick_node(&spec, &mut picks, "people", ada.as_object().unwrap()));
        assert!(picks.is_empty());

        // The picking block's own query is not narrowed; the one that reads the filter is.
        picks.insert("who".into(), Pick { column: "stale".into(), expr: None, values: vec![json!("Ada")] });
        assert!(picks_for(&spec, &spec.queries[0], &picks).is_empty());
        let seen = picks_for(&spec, &spec.queries[1], &picks);
        assert_eq!(seen["who"].column, "name", "the column is the spec's as it stands");
        assert_eq!(seen["who"].expr.as_deref(), Some("p.name"));
        assert_eq!(picked_columns(&spec, "people"), ["name"]);
        assert!(picked_columns(&spec, "jobs").is_empty());
    }

    #[test]
    fn a_picked_cell_is_a_number_a_null_or_text() {
        assert_eq!(pick_value("12", true), json!(12));
        assert_eq!(pick_value("2.5", true), json!(2.5));
        assert_eq!(pick_value("12", false), json!("12"));
        assert_eq!(pick_value("1,200", true), json!("1,200"));
        assert_eq!(pick_value("NULL", false), Json::Null);
        assert_eq!(pick_text(&Json::Null), "NULL");
        assert_eq!(pick_text(&json!("web")), "web");
        assert_eq!(pick_text(&json!(12)), "12");
    }

    fn total(run: &Run) -> String {
        run.results["total"].result.rows[0][0].clone()
    }

    #[test]
    fn a_pick_narrows_the_queries_that_read_it_and_reuses_the_rest() {
        let base = std::env::var_os("KHONSU_TEST_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("view-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::db::create(&dir.join("graph")).unwrap();
        for statement in [
            "CREATE (:Order {channel: 'web', amount: 10})",
            "CREATE (:Order {channel: 'shop', amount: 20})",
            "CREATE (:Order {channel: 'web', amount: 5})",
            "CREATE (:Order {amount: 1})",
        ] {
            crate::db::run(khonsu_core::Language::Cypher, statement).unwrap();
        }
        let path = dir.join("board.page");
        std::fs::write(&path, BOARD).unwrap();

        let fresh = load(&path, &HashMap::new(), &HashMap::new());
        assert_eq!(fresh.spec_error, None);
        assert_eq!(total(&fresh), "4");
        assert!(fresh.report.is_none());
        assert!(fresh.blocks[3].has_graph, "{:?}", fresh.blocks[3]);
        assert_eq!(fresh.results["orders"].result.graph.as_ref().map(|g| g.nodes.len()), Some(4));

        let mut picks = HashMap::new();
        picks.insert(
            "channel".to_string(),
            Pick {
                column: "channel".into(),
                expr: Some("o.channel".into()),
                values: vec![json!("web")],
            },
        );
        let narrowed = load(&path, &picks, &fresh.outcomes);
        assert_eq!(total(&narrowed), "2");
        // The picking block's own query is not narrowed, and neither it nor a
        // query that reads no filter ran again: the same result comes back.
        for unchanged in ["by_channel", "count"] {
            assert!(
                Arc::ptr_eq(&fresh.results[unchanged], &narrowed.results[unchanged]),
                "{unchanged} ran again"
            );
            assert_eq!(fresh.results[unchanged].id, narrowed.results[unchanged].id);
        }
        assert_ne!(fresh.results["total"].id, narrowed.results["total"].id);
        assert_eq!(narrowed.results["by_channel"].result.rows.len(), 3);

        // The grid's NULL picks the orders with no channel.
        picks.get_mut("channel").unwrap().values = vec![Json::Null];
        assert_eq!(total(&load(&path, &picks, &narrowed.outcomes)), "1");

        // A filter that takes several reads any of them.
        let mut several = HashMap::new();
        several.insert("tags".to_string(), Pick { column: "n".into(), expr: Some("o.amount".into()), values: vec![json!(10), json!(20)] });
        let tagged = load(&path, &several, &fresh.outcomes);
        assert_eq!(tagged.results["orders"].result.graph.as_ref().map(|g| g.nodes.len()), Some(2));

        // A reload reuses nothing: every query runs.
        let reloaded = load(&path, &picks, &HashMap::new());
        assert!(!Arc::ptr_eq(&fresh.results["count"], &reloaded.results["count"]));

        // The window holds the graph open for writing, but a page's
        // query only reads: the engine refuses it, whether or not anything
        // reading the text could tell it writes.
        for write in ["CREATE (:Order {amount: 99})", r"MATCH (o:Order) WHERE o.channel <> 'a\'b' SET o.amount = 0"] {
            assert!(crate::query::run(khonsu_core::Language::Cypher, write).is_err(), "{write}");
        }
        assert_eq!(total(&load(&path, &HashMap::new(), &HashMap::new())), "4");

        // A spec whose query says it writes does not validate: nothing of it runs.
        let one = |query: &str, block: &str| format!(r#"{{"format": "khonsu-page", "version": 1, "queries": {{"q": {{"cypher": "{query}"}}}}, "root": {{"type": "card", "query": "{block}"}}}}"#);
        std::fs::write(dir.join("writes.page"), one("CREATE (:Order {amount: 7}) RETURN 1 AS n", "q")).unwrap();
        let writes = load(&dir.join("writes.page"), &HashMap::new(), &HashMap::new());
        assert!(writes.spec_error.as_deref().is_some_and(|e| e.contains("writes (CREATE)")), "{:?}", writes.spec_error);
        assert!(writes.blocks.is_empty());
        assert_eq!(total(&load(&path, &HashMap::new(), &HashMap::new())), "4");

        // A spec that does not validate, or is not there, runs nothing and says where.
        std::fs::write(dir.join("broken.page"), one("RETURN 1 AS n", "nope")).unwrap();
        let broken = load(&dir.join("broken.page"), &HashMap::new(), &HashMap::new());
        assert!(broken.spec_error.as_deref().is_some_and(|e| e.contains("broken.page:1:")), "{:?}", broken.spec_error);
        assert!(broken.blocks.is_empty() && broken.spec.is_none());
        // A report that is not there fails its findings, not the page's queries.
        std::fs::write(dir.join("gone.page"), r#"{"format": "khonsu-page", "version": 1, "report": "no.json", "root": {"type": "findings"}}"#).unwrap();
        let unreported = load(&dir.join("gone.page"), &HashMap::new(), &HashMap::new());
        assert!(unreported.spec_error.is_none());
        assert!(unreported.report.unwrap().unwrap_err().contains("no.json"));
        std::fs::remove_file(dir.join("gone.page")).unwrap();
        assert!(load(&dir.join("gone.page"), &HashMap::new(), &HashMap::new()).spec_error.is_some());

        // An open that fails leaves the graph that was open in place: the
        // window still shows it, so it must still answer.
        let open = crate::db::current().expect("a graph is open");
        let not_a_graph = dir.join("not-a-graph");
        std::fs::create_dir_all(&not_a_graph).unwrap();
        std::fs::write(not_a_graph.join("notes.txt"), "x").unwrap();
        assert!(crate::db::open(&dir.join("missing"), false).is_err());
        assert!(crate::db::open(&not_a_graph, false).is_err());
        assert!(crate::db::create(&not_a_graph).is_err());
        assert_eq!(crate::db::current(), Some(open.clone()));
        assert_eq!(total(&load(&path, &HashMap::new(), &HashMap::new())), "4");
        // The same graph reopened read-only, and back, is one graph throughout.
        assert!(crate::db::open(&open.path, true).unwrap().read_only);
        assert!(crate::db::run(khonsu_core::Language::Cypher, "CREATE (:Order {amount: 2})").is_err());
        assert!(!crate::db::open(&open.path, false).unwrap().read_only);
        assert_eq!(total(&load(&path, &HashMap::new(), &HashMap::new())), "4");
        crate::db::close();
        std::fs::remove_dir_all(&dir).ok();
    }
}
