mod common;

use common::TestDir;
use khonsu_core::protocol::SyncMode;
use khonsu_core::report::Report;
use khonsu_core::settings::{RunStatus, Source, SyncRun};
use khonsu_core::template::{StepStatus, Template};
use khonsu_core::{Graph, Language, QueryOptions};
use serde_json::{json, Map, Value};
use std::sync::atomic::AtomicBool;

/// `web -CALLS-> api -CALLS-> db`, written as a source named `shop` would.
/// `api` holds a password and an access key.
fn graph(dir: &TestDir) -> Graph {
    let mut graph = Graph::create(dir.graph(), "test").unwrap();
    let mut run = |text: &str| {
        graph.run(Language::Cypher, text, &Map::new(), QueryOptions::default()).unwrap();
    };
    for (name, extra) in [("web", ""), ("api", ", password: 'hunter2', deploy_key: 'AKIAIOSFODNN7EXAMPLE'"), ("db", "")] {
        run(&format!("CREATE (:Service {{name: '{name}', khonsu_id: 'shop/{name}', khonsu_source: 'shop'{extra}}})"));
    }
    for (from, to) in [("web", "api"), ("api", "db")] {
        run(&format!(
            "MATCH (x:Service {{name: '{from}'}}), (y:Service {{name: '{to}'}}) CREATE (x)-[:CALLS {{khonsu_id: 'shop/{from}>{to}', khonsu_source: 'shop'}}]->(y)"
        ));
    }
    graph
}

fn template() -> Template {
    let text = json!({
        "format": "khonsu-template",
        "version": 1,
        "id": "callers",
        "revision": "1",
        "name": "Callers",
        "question": "What calls this?",
        "claim": "What the data says calls it.",
        "requires": { "node_labels": ["Service"], "relationship_types": ["CALLS"] },
        "parameters": [{ "name": "service", "kind": "node" }],
        "steps": [
            { "id": "callers", "kind": "walk", "from": ["$service"], "direction": "in", "types": ["CALLS"] },
            { "id": "everything", "kind": "query", "cypher": "MATCH (s:Service) RETURN s AS service, s.password AS password, s.deploy_key AS deploy_key ORDER BY s.khonsu_id", "resource_column": "service" },
        ],
    });
    Template::parse(&text.to_string()).unwrap()
}

fn source(dir: &TestDir, status: RunStatus) -> Source {
    Source {
        id: "shop".into(),
        name: "shop".into(),
        plugin: "csv".into(),
        graph: dir.graph(),
        config: Map::new(),
        secret_keys: Vec::new(),
        cursor: None,
        patterns: Vec::new(),
        last_sync: None,
        runs: vec![SyncRun {
            run_id: "shop#1".into(),
            number: 1,
            mode: SyncMode::Full,
            started_at: 10,
            ended_at: 11,
            status,
            plugin: "csv@0".into(),
            received_nodes: 3,
            received_edges: 2,
            removals_applied: status == RunStatus::Complete,
            cursor_advanced: false,
            gaps: if status == RunStatus::Complete { vec![] } else { vec!["the orders table".into()] },
            message: String::new(),
        }],
    }
}

fn service(name: &str) -> Map<String, Value> {
    Map::from_iter([("service".to_string(), json!(format!("shop/{name}")))])
}

#[test]
fn a_cancelled_run_says_so_and_claims_nothing() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let run = graph.run_template(&template(), &service("db"), 200, &[], &AtomicBool::new(true)).unwrap();
    assert!(run.cancelled && !run.complete);
    assert!(run.steps.iter().all(|step| step.status == StepStatus::Cancelled), "{:?}", run.steps);
    assert!(run.findings.is_empty());
    assert!(run.gaps.iter().any(|gap| gap.contains("cancelled")), "{:?}", run.gaps);
}

#[test]
fn a_source_not_read_completely_makes_the_run_incomplete() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let whole = graph.run_template(&template(), &service("db"), 200, &[source(&dir, RunStatus::Complete)], &AtomicBool::new(false)).unwrap();
    assert!(whole.complete, "{:?}", whole.gaps);

    let partial = graph.run_template(&template(), &service("db"), 200, &[source(&dir, RunStatus::Partial)], &AtomicBool::new(false)).unwrap();
    assert!(!partial.complete);
    assert!(partial.gaps.iter().any(|gap| gap.contains("shop#1") && gap.contains("partial")), "{:?}", partial.gaps);
    // The findings themselves are the same: what differs is how far to trust an absence.
    assert_eq!(whole.finding_ids(), partial.finding_ids());

    // A source nobody configured here has unknown coverage, which is not a gap.
    let unknown = graph.run_template(&template(), &service("db"), 200, &[], &AtomicBool::new(false)).unwrap();
    assert!(unknown.complete);
}

#[test]
fn a_run_is_the_same_twice_and_its_findings_point_at_records() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let cancel = AtomicBool::new(false);
    let first = graph.run_template(&template(), &service("db"), 200, &[], &cancel).unwrap();
    let again = graph.run_template(&template(), &service("db"), 200, &[], &cancel).unwrap();
    assert_eq!(first.findings, again.findings);
    assert_eq!(first.evidence, again.evidence);

    let callers: Vec<&str> = first.findings.iter().filter(|finding| finding.step == "callers").map(|finding| finding.resource.known().unwrap().as_str()).collect();
    assert_eq!(callers, ["node:shop/api", "node:shop/web"], "nearest first");
    let web = &first.findings[1];
    let path = web.path.as_ref().unwrap();
    assert_eq!(path.hops, ["db <-[CALLS]- api", "api <-[CALLS]- web"]);
    assert_eq!(path.refs.iter().map(|hop| (hop.edge.as_str(), hop.along)).collect::<Vec<_>>(), [("rel:shop/api>db", false), ("rel:shop/web>api", false)]);
    let held: Vec<&str> = first.evidence.iter().map(|record| record.evidence_id.as_str()).collect();
    for finding in &first.findings {
        assert!(finding.evidence_ids.iter().all(|id| held.contains(&id.as_str())), "{finding:?}");
    }
}

#[test]
fn secrets_stay_out_of_a_run_a_report_and_its_markdown() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let run = graph.run_template(&template(), &service("db"), 200, &[], &AtomicBool::new(false)).unwrap();
    let api = run.findings.iter().find(|finding| finding.step == "everything" && finding.resource.known().is_some_and(|id| id == "node:shop/api")).unwrap().clone();
    assert_eq!(api.values["password"], "[redacted]");
    assert_eq!(api.values["deploy_key"], "[redacted]");
    assert_eq!(api.values["service"], "node:shop/api", "a record in a cell is named, not copied");

    let report = Report::new(&template(), run, "test", None);
    for text in [serde_json::to_string(&report).unwrap(), report.to_markdown()] {
        assert!(!text.contains("hunter2"), "a password got out");
        assert!(!text.contains("AKIAIOSFODNN7EXAMPLE"), "an access key got out");
        assert!(text.contains("[redacted]"));
    }
    let record = report.run.evidence.iter().find(|record| record.evidence_id == "node:shop/api").unwrap();
    assert_eq!(record.redacted, ["deploy_key", "password"]);
}

#[test]
fn a_report_verifies_and_renders_observations_apart_from_derived_findings() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let run = graph.run_template(&template(), &service("db"), 200, &[], &AtomicBool::new(false)).unwrap();
    let report = Report::new(&template(), run, "test", None);
    assert!(report.verify().ok);

    let page = report.to_markdown();
    let at = |heading: &str| page.find(heading).unwrap_or_else(|| panic!("no {heading}"));
    let (derived, observations) = (at("## Derived findings"), at("## Observations"));
    assert!(derived < observations);
    assert!(page.contains("## Evidence") && page.contains("## Data gaps") && page.contains("## Steps"));
    assert!(page.contains("khonsu investigate report verify"));
}

#[test]
fn an_earlier_version_one_report_keeps_its_digest() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let run = graph.run_template(&template(), &service("db"), 200, &[], &AtomicBool::new(false)).unwrap();
    let report = Report::new(&template(), run, "test", None);
    let Value::Object(mut legacy) = serde_json::to_value(&report).unwrap() else { unreachable!() };
    let finding_id = &report.run.findings[0].finding_id;
    for field in ["actions", "notes", "reviews"] {
        assert!(!legacy.contains_key(field));
    }
    legacy.shift_remove("digest");
    legacy.insert("actions".into(), json!([
        {"seq": 1, "at": 1, "actor": "test", "action": "run", "id": "blast-radius", "outcome": "ok"}
    ]));
    legacy.insert("notes".into(), json!([
        {"note_id": "note:1", "kind": "hypothesis", "text": "check fallback", "by": "test", "at": 2}
    ]));
    legacy.insert("reviews".into(), json!({
        (finding_id): {"state": "needs_more", "by": "reviewer", "at": 3}
    }));
    legacy.insert("digest".into(), json!(""));
    let mut legacy = Value::Object(legacy);
    legacy["digest"] = json!(khonsu_core::util::sha256_hex(legacy.to_string().as_bytes()));

    let report = Report::parse(&legacy.to_string()).unwrap();
    assert!(report.verify().ok);
    assert_eq!(serde_json::to_value(report).unwrap(), legacy);

    legacy["notes"][0]["text"] = json!("edited");
    let changed = Report::parse(&legacy.to_string()).unwrap();
    assert!(!changed.verify().ok);
}

#[test]
fn a_replay_on_the_same_data_agrees_and_on_changed_data_says_what_moved() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let cancel = AtomicBool::new(false);
    let run = graph.run_template(&template(), &service("db"), 200, &[], &cancel).unwrap();
    let report = Report::new(&template(), run, "test", None);

    let same = report.replay(&mut graph, &Map::new(), &[], &cancel).unwrap();
    assert!(same.same, "{same:?}");
    assert_eq!((same.added.len(), same.removed.len()), (0, 0));

    for text in [
        "CREATE (:Service {name: 'batch', khonsu_id: 'shop/batch', khonsu_source: 'shop'})",
        "MATCH (x:Service {name: 'batch'}), (y:Service {name: 'db'}) CREATE (x)-[:CALLS {khonsu_id: 'shop/batch>db', khonsu_source: 'shop'}]->(y)",
    ] {
        graph.run(Language::Cypher, text, &Map::new(), QueryOptions::default()).unwrap();
    }
    let moved = report.replay(&mut graph, &Map::new(), &[], &cancel).unwrap();
    assert!(!moved.same);
    assert_eq!(serde_json::to_value(moved.graph_state).unwrap(), "changed");
    assert_eq!(moved.removed.len(), 0);
    assert_eq!(moved.added.len(), 2, "a new caller, and a new row: {:?}", moved.added);
    assert_eq!(moved.unchanged, report.run.findings.len());
}

#[test]
fn parameterized_amount_rejects_negative_zero_and_over_cap_values() {
    let dir = TestDir::new();
    let mut graph = graph(&dir);
    let spec = json!({
        "format": "khonsu-template",
        "version": 1,
        "id": "capped",
        "revision": "1",
        "name": "Capped",
        "question": "List services",
        "claim": "Services in the graph.",
        "requires": { "node_labels": ["Service"], "relationship_types": [] },
        "parameters": [{ "name": "limit", "kind": "integer", "default": 10 }],
        "steps": [{
            "id": "list",
            "kind": "query",
            "cypher": "MATCH (s:Service) RETURN s.name AS name",
            "max_rows": "$limit"
        }]
    });
    let tpl = Template::parse(&spec.to_string()).unwrap();
    let cancel = AtomicBool::new(false);

    for bad in [-5i64, 0, (khonsu_core::template::MAX_ROWS as i64) + 1] {
        let params = Map::from_iter([("limit".to_string(), json!(bad))]);
        let err = graph.run_template(&tpl, &params, 200, &[], &cancel).unwrap_err();
        assert_eq!(err.kind, "usage", "bad={bad}: {err:?}");
    }
    let ok = graph
        .run_template(&tpl, &Map::from_iter([("limit".to_string(), json!(2))]), 200, &[], &cancel)
        .unwrap();
    assert_eq!(ok.findings.len(), 2);

    // Invalid default on a parameterized amount is rejected at template parse time.
    let mut bad_default = spec.clone();
    bad_default["parameters"][0]["default"] = json!(-1);
    assert_eq!(Template::parse(&bad_default.to_string()).unwrap_err().kind, "invalid");
}
