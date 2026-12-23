//! Running a spec: reading it and its report, running its queries, and preparing what each block draws.
//!
//! A query in the ontology's words (`khonsu_page::semantic`) runs as the statement it was rewritten
//! into for the open graph; one the graph cannot answer fails with the reason, like any other query.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use khonsu_page::model::{self, Spec};
use khonsu_page::report::{self, ReportView};

use super::prepare::{prepare, PreparedBlock, Words};
use crate::query::{QueryOutcome, QueryResult};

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

/// Each query's outcome by name.
pub type Outcomes = HashMap<String, Result<Arc<Ran>, Words>>;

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
    /// The statement each semantic query ran as, by query name.
    pub ran_as: HashMap<String, String>,
}

/// Read, parse, validate, run, prepare. Blocking — it holds the graph for as long as the
/// queries take.
pub fn load(path: &Path) -> Run {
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
                ran_as: HashMap::new(),
            };
        }
    };

    // Every query runs once, however many blocks draw from it, and only after
    // it has been shown to read and nothing else: opening a file someone sent
    // must not be what runs its `DROP` or `COPY … TO`.
    // The check is on the statement as written; the engine refuses a write as well.
    // What the semantic queries read: the library, and the graph's own labels and types.
    let meaning = khonsu_page::semantic::used(&spec)
        .then(|| Ok::<_, String>((khonsu_page::semantic::library(path, &spec)?, crate::db::schema().map_err(|e| e.message)?)));
    let mut outcomes: Outcomes = HashMap::new();
    let mut ran_as = HashMap::new();
    for query in &spec.queries {
        let statement = match (&meaning, model::writing_keyword(query.language, &query.text)) {
            (_, Some(word)) => Err(Words::keyed("page.query_writes", &[&query.name, &word])),
            (Some(Ok((library, schema))), None) => match khonsu_page::semantic::statement(library, schema, query) {
                Ok(Some(ready)) => {
                    ran_as.insert(query.name.clone(), ready.statement.clone());
                    Ok(ready.statement)
                }
                Ok(None) => Ok(query.text.clone()),
                Err(refused) => Err(Words::plain(refused.to_string())),
            },
            (Some(Err(message)), None) if query.semantic => Err(Words::plain(message.clone())),
            _ => Ok(query.text.clone()),
        };
        let outcome = statement.and_then(|statement| match crate::query::run(query.language, &statement) {
            Ok(QueryOutcome::Rows(result)) => Ok(Arc::new(Ran::new(result))),
            Err(e) => Err(Words::plain(format!("{e:#}"))),
        });
        outcomes.insert(query.name.clone(), outcome);
    }

    let report = spec.report.as_deref().map(|file| report::load(path, file).map(|report| report::view(&report)));

    // Reading the page has already said every block's query exists.
    let blocks = spec
        .blocks
        .iter()
        .map(|block| prepare(block, outcomes.get(&block.query)))
        .collect();

    let results = outcomes
        .iter()
        .filter_map(|(name, outcome)| {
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
        ran_as,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOARD: &str = r#"{
  "format": "khonsu-page", "version": 1,
  "queries": {
    "by_channel": {"cypher": "MATCH (o:Order) RETURN o.channel AS channel, count(o) AS amount ORDER BY channel"},
    "total": {"cypher": "MATCH (o:Order) RETURN count(o) AS total"},
    "count": {"cypher": "MATCH (o:Order) RETURN count(o) AS n"},
    "orders": {"cypher": "MATCH (o:Order) RETURN o"}
  },
  "root": {"type": "column", "children": [
    {"type": "table", "id": "channels", "query": "by_channel"},
    {"type": "card", "query": "total"},
    {"type": "card", "query": "count"},
    {"type": "graph", "query": "orders"},
    {"type": "table", "id": "amounts", "query": "count"}
  ]}
}"#;

    fn total(run: &Run) -> String {
        run.results["total"].result.rows[0][0].clone()
    }

    #[test]
    fn a_page_runs_its_queries_read_only() {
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

        let fresh = load(&path);
        assert_eq!(fresh.spec_error, None);
        assert_eq!(total(&fresh), "4");
        assert!(fresh.report.is_none());
        assert!(fresh.blocks[3].has_graph, "{:?}", fresh.blocks[3]);
        assert_eq!(fresh.results["orders"].result.graph.as_ref().map(|g| g.nodes.len()), Some(4));

        // The window holds the graph open for writing, but a page's
        // query only reads: the engine refuses it, whether or not anything
        // reading the text could tell it writes.
        for write in ["CREATE (:Order {amount: 99})", r"MATCH (o:Order) WHERE o.channel <> 'a\'b' SET o.amount = 0"] {
            assert!(crate::query::run(khonsu_core::Language::Cypher, write).is_err(), "{write}");
        }
        assert_eq!(total(&load(&path)), "4");

        // A query in the ontology's words runs as the labels of this graph, by the mapping beside the page;
        // a concept the graph holds nothing of fails that query alone, and says so.
        std::fs::create_dir_all(dir.join("ontology")).unwrap();
        std::fs::write(
            dir.join("ontology/orders.mapping.json"),
            r#"{"format": "khonsu-mapping", "version": 1, "id": "orders", "revision": "1", "labels": [{"label": "Order", "concept": "Event"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("meaning.page"),
            r#"{"format": "khonsu-page", "version": 1, "ontology": "ontology",
                "queries": {"events": {"cypher": "MATCH (e:Event) RETURN count(e) AS n", "semantic": true},
                            "places": {"cypher": "MATCH (l:Location) RETURN count(l) AS n", "semantic": true},
                            "plain": {"cypher": "MATCH (o:Order) RETURN count(o) AS n"}},
                "root": {"type": "row", "children": [{"type": "card", "query": "events"}, {"type": "card", "query": "places"}, {"type": "card", "query": "plain"}]}}"#,
        )
        .unwrap();
        let meaning = load(&dir.join("meaning.page"));
        assert_eq!(meaning.spec_error, None);
        assert_eq!(meaning.results["events"].result.rows[0][0], "4");
        assert_eq!(meaning.ran_as["events"], "MATCH (e:Order) RETURN count(e) AS n");
        assert!(!meaning.results.contains_key("places") && meaning.results.contains_key("plain"));
        assert!(format!("{:?}", meaning.blocks[1]).contains("the graph holds nothing of Location"), "{:?}", meaning.blocks[1]);
        assert!(!meaning.ran_as.contains_key("plain"));

        // A spec whose query says it writes does not validate: nothing of it runs.
        let one = |query: &str, block: &str| format!(r#"{{"format": "khonsu-page", "version": 1, "queries": {{"q": {{"cypher": "{query}"}}}}, "root": {{"type": "card", "query": "{block}"}}}}"#);
        std::fs::write(dir.join("writes.page"), one("CREATE (:Order {amount: 7}) RETURN 1 AS n", "q")).unwrap();
        let writes = load(&dir.join("writes.page"));
        assert!(writes.spec_error.as_deref().is_some_and(|e| e.contains("writes (CREATE)")), "{:?}", writes.spec_error);
        assert!(writes.blocks.is_empty());
        assert_eq!(total(&load(&path)), "4");

        // A spec that does not validate, or is not there, runs nothing and says where.
        std::fs::write(dir.join("broken.page"), one("RETURN 1 AS n", "nope")).unwrap();
        let broken = load(&dir.join("broken.page"));
        assert!(broken.spec_error.as_deref().is_some_and(|e| e.contains("broken.page:1:")), "{:?}", broken.spec_error);
        assert!(broken.blocks.is_empty() && broken.spec.is_none());
        // A report that is not there fails its findings, not the page's queries.
        std::fs::write(dir.join("gone.page"), r#"{"format": "khonsu-page", "version": 1, "report": "no.json", "root": {"type": "findings"}}"#).unwrap();
        let unreported = load(&dir.join("gone.page"));
        assert!(unreported.spec_error.is_none());
        assert!(unreported.report.unwrap().unwrap_err().contains("no.json"));
        std::fs::remove_file(dir.join("gone.page")).unwrap();
        assert!(load(&dir.join("gone.page")).spec_error.is_some());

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
        assert_eq!(total(&load(&path)), "4");
        // The same graph reopened read-only, and back, is one graph throughout.
        assert!(crate::db::open(&open.path, true).unwrap().read_only);
        assert!(crate::db::run(khonsu_core::Language::Cypher, "CREATE (:Order {amount: 2})").is_err());
        assert!(!crate::db::open(&open.path, false).unwrap().read_only);
        assert_eq!(total(&load(&path)), "4");
        crate::db::close();
        std::fs::remove_dir_all(&dir).ok();
    }
}
