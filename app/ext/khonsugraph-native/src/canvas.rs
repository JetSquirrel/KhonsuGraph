//! `canvas.*` methods (see `lib.rs`): what the graph canvas asks of the graph and of khonsu-core.
//!
//! The canvas keeps its own state in the window (`app/src/canvas`): the nodes it draws, the walk
//! filters, the last walk, the views to go back to. What is here is what needs the graph, the
//! configured sources or a plugin: neighbors, walks, evidence, saved investigations and plugin
//! analyses. Nothing here holds a canvas's state, so every method is given what it works on.
//!
//! Words are the window's: a row whose value is one of a fixed set ("Not supplied", "Complete")
//! is sent as the key of that text (`evidence.unknown`), which `tr` turns into the language shown.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use khonsu_core::evidence::{self, Assertion, Confidence, Evidence, Field, SourceCoverage};
use khonsu_core::explore::{Direction, Exploration, ExploreRequest};
use khonsu_core::investigation::{Capture, SavedQuery};
use khonsu_core::plugin_analysis::{Offered, Report};
use khonsu_core::protocol::HopRef;
use khonsu_core::settings::{self, RunStatus};
use khonsu_core::util::format_unix_time;
use khonsu_core::{GraphData, GraphEdge, GraphNode};
use serde::Serialize;
use serde_json::{json, Value as Json};

use crate::{arg, db, error_json, json as to_json, unknown, Reply};

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // {id} → GraphData: the node's relationships and the nodes at their other ends.
        "canvas.neighbors" => to_json(&db::neighbors(arg(args, "id")?).map_err(error_json)?),
        // {ids} → GraphData: those nodes, for relationship ends a result left out.
        "canvas.nodes" => to_json(&db::nodes_by_id(&arg::<Vec<i64>>(args, "ids")?).map_err(error_json)?),
        // {starts, direction, relTypes, maxHops, token} → Exploration. `canvas.cancel` with the same
        // token stops it at its next query; what it found until then comes back, marked cancelled.
        "canvas.explore" => {
            let request = walk_request(args)?;
            let token: String = arg(args, "token")?;
            let cancel = begin(&token);
            let walk = db::explore(&request, &cancel);
            end(&token);
            to_json(&walk.map_err(error_json)?)
        }
        // {token} → null. Stops the walk or analysis started with that token. Quick: fine for `callSync`.
        "canvas.cancel" => {
            let token: String = arg(args, "token")?;
            if let Some(cancel) = CANCELS.lock().unwrap_or_else(PoisonError::into_inner).get(&token) {
                cancel.store(true, Ordering::Relaxed);
            }
            Ok(Json::Null)
        }
        // {node} or {edge, ends}, and {walk?} → Inspected: what the inspector shows for a selection.
        // `ends` are the relationship's two nodes; `walk` is the last walk, for the path to the node.
        "canvas.inspect" => {
            let sources = settings::load_sources();
            let walk: Option<Exploration> = arg(args, "walk")?;
            if let Some(node) = arg::<Option<GraphNode>>(args, "node")? {
                let record = evidence::for_node(&node, &sources);
                let path = walk.as_ref().map(|walk| explained_path(walk, node.id)).unwrap_or_default();
                let path_copy = walk
                    .as_ref()
                    .and_then(|walk| evidence::for_path(walk, node.id, &sources))
                    .map(|record| serde_json::to_string_pretty(&record).expect("evidence serializes"));
                return to_json(&Inspected {
                    properties: evidence::masked_properties(&node.properties),
                    evidence: evidence_view(&record),
                    path,
                    path_copy,
                });
            }
            let edge: GraphEdge = arg(args, "edge")?;
            let ends: Vec<GraphNode> = arg::<Option<Vec<GraphNode>>>(args, "ends")?.unwrap_or_default();
            let record = evidence::for_edge(&edge, &ends, &sources);
            to_json(&Inspected {
                properties: evidence::masked_properties(&edge.properties),
                evidence: evidence_view(&record),
                path: Vec::new(),
                path_copy: None,
            })
        }
        // {walk, target} → GraphData | null: only the nodes and relationships on the walk's path to
        // `target`; null when the walk did not reach it, or it is a start.
        "canvas.path" => {
            let walk: Exploration = arg(args, "walk")?;
            to_json(&path_graph(&walk, arg(args, "target")?))
        }
        // {path, query?, walk: {starts, direction, relTypes, maxHops}, target?, pathRefs?} → null.
        // Records the walk against the open graph and writes it to `path`, replacing a file there:
        // the save dialog has already asked. The graph is not touched.
        "canvas.saveInvestigation" => {
            let path: PathBuf = arg(args, "path")?;
            let walk: Json = arg(args, "walk")?;
            let capture = Capture {
                name: path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default(),
                query: arg::<Option<SavedQuery>>(args, "query")?,
                walk: Some(walk_request(&walk)?),
                target: arg(args, "target")?,
                path_refs: arg::<Option<Vec<HopRef>>>(args, "pathRefs")?.unwrap_or_default(),
                page: None,
            };
            let saved = db::capture_investigation(capture).map_err(|error| error.message)?;
            saved.save(&path, true).map_err(|error| error.message)?;
            Ok(Json::Null)
        }
        // {} → [{key, info}]: every analysis the approved plugins offer. `key` names one to
        // `canvas.analyze`; `info` is the plugin's `AnalysisInfo`, its words and translations included.
        "canvas.analyses" => Ok(Json::Array(
            cached_offered_analyses().iter().map(|offered| json!({"key": analysis_key(offered), "info": offered.info})).collect(),
        )),
        // {key, token} → {report, walks} | null. Runs the analysis over the whole graph, not just the
        // canvas. `walks` gives each finding's candidate path as a walk, by finding ID, for those that
        // have one. Null when `canvas.cancel` stopped it. A failure is the plugin's own words.
        "canvas.analyze" => {
            let key: String = arg(args, "key")?;
            let token: String = arg(args, "token")?;
            let offered = cached_offered_analyses()
                .into_iter()
                .find(|offered| analysis_key(offered) == key)
                .ok_or_else(|| format!("no plugin offers the analysis {key}"))?;
            let cancel = begin(&token);
            let report = db::run_analysis(&offered, &cancel);
            end(&token);
            match report? {
                Some(report) => Ok(json!({"walks": finding_walks(&report), "report": report})),
                None => Ok(Json::Null),
            }
        }
        _ => unknown(method),
    }
}

/// The flags of walks and analyses that are running, by the token the window gave each.
static CANCELS: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn begin(token: &str) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    CANCELS.lock().unwrap_or_else(PoisonError::into_inner).insert(token.to_string(), cancel.clone());
    cancel
}

fn end(token: &str) {
    CANCELS.lock().unwrap_or_else(PoisonError::into_inner).remove(token);
}

/// What to walk, as the window sends it: `{starts, direction, relTypes, maxHops}`. The caps on
/// nodes and relationships are the engine's defaults.
fn walk_request(args: &Json) -> Result<ExploreRequest, String> {
    Ok(ExploreRequest {
        direction: arg::<Direction>(args, "direction")?,
        rel_types: arg::<Option<Vec<String>>>(args, "relTypes")?.unwrap_or_default(),
        max_hops: arg(args, "maxHops")?,
        ..ExploreRequest::new(arg(args, "starts")?)
    })
}

/// A value the inspector shows: a text of the window's own by its key, then `text` as it is.
/// "Complete (run-7)" is `evidence.coverage.complete` and ` (run-7)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Words {
    pub key: Option<&'static str>,
    pub text: String,
}

impl Words {
    fn text(text: impl Into<String>) -> Self {
        Self { key: None, text: text.into() }
    }

    fn key(key: &'static str) -> Self {
        Self { key: Some(key), text: String::new() }
    }

    fn unknown() -> Self {
        Self::key("evidence.unknown")
    }
}

/// What the inspector shows for a selected node or relationship.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Inspected {
    /// The record's properties as they may be shown: what the evidence masked is masked here too,
    /// so the list does not show what the evidence says it hid.
    properties: serde_json::Map<String, Json>,
    evidence: EvidenceView,
    /// The hops the last walk took to the node, in words.
    path: Vec<String>,
    /// That path's evidence as JSON, to copy.
    path_copy: Option<String>,
}

#[derive(Serialize)]
struct EvidenceView {
    /// The evidence ID: what a plugin's finding names its resource by.
    id: String,
    rows: Vec<(&'static str, Words)>,
    stable: bool,
    redacted: Vec<String>,
    /// The whole record as JSON, to copy.
    copy: String,
}

fn evidence_view(record: &Evidence) -> EvidenceView {
    EvidenceView {
        id: record.evidence_id.clone(),
        rows: evidence_rows(record),
        stable: record.stable,
        redacted: record.redacted.clone(),
        copy: serde_json::to_string_pretty(record).expect("evidence serializes"),
    }
}

/// The hops to `target` in words, when the walk reached it from a start.
pub fn explained_path(walk: &Exploration, target: i64) -> Vec<String> {
    walk.path_to(target).unwrap_or_default().into_iter().map(|hop| walk.explain(hop)).collect()
}

/// A source's last run in words, for the inspector.
pub fn coverage_text(coverage: &SourceCoverage) -> Words {
    let status = match coverage.status {
        RunStatus::Complete => "evidence.coverage.complete",
        RunStatus::Partial => "evidence.coverage.partial",
        RunStatus::Failed => "evidence.coverage.failed",
        RunStatus::Cancelled => "evidence.coverage.cancelled",
    };
    Words { key: Some(status), text: format!(" ({})", coverage.run_id) }
}

/// The evidence for a record, as the rows the inspector shows: each a key for its name, and its value.
pub fn evidence_rows(record: &Evidence) -> Vec<(&'static str, Words)> {
    let text = |field: &Field<String>| field.known().map_or_else(Words::unknown, Words::text);
    let time = |field: &Field<u64>| field.known().map_or_else(Words::unknown, |at| Words::text(format_unix_time(*at)));
    let assertion = match record.assertion {
        Assertion::Explicit => "evidence.explicit",
        Assertion::Derived => "evidence.derived",
        Assertion::Unknown => "evidence.unknown",
    };
    vec![
        ("evidence.id", Words::text(record.evidence_id.clone())),
        ("evidence.source", text(&record.source)),
        ("evidence.plugin", text(&record.plugin)),
        ("evidence.written", time(&record.record_written_at)),
        ("evidence.last_sync", time(&record.source_last_successful_sync)),
        ("evidence.coverage", record.source_coverage.known().map_or_else(Words::unknown, coverage_text)),
        ("evidence.snapshot", text(&record.source_snapshot)),
        ("evidence.assertion", Words::key(assertion)),
        ("evidence.confidence", record.confidence.known().map_or_else(Words::unknown, |c| confidence_text(*c))),
        ("evidence.what_showed", text(&record.evidence)),
    ]
}

/// A confidence, as the key of its text.
pub fn confidence_text(confidence: Confidence) -> Words {
    Words::key(match confidence {
        Confidence::Confirmed => "evidence.confirmed",
        Confidence::Inferred => "evidence.inferred",
        Confidence::Unconfirmed => "evidence.unconfirmed",
    })
}

/// Which run of an analysis this is about: plugins each name their own.
pub fn analysis_key(offered: &Offered) -> String {
    format!("{}/{}", offered.plugin.id(), offered.info.id)
}

/// Each finding's candidate path as a walk, for Path Explorer to show and go on from. A finding
/// keeps its hops out of its JSON, since they are this graph's internal IDs; the window needs them
/// to draw the path, so they go beside the report.
fn finding_walks(report: &Report) -> BTreeMap<String, Exploration> {
    report.findings.iter().filter_map(|finding| Some((finding.finding_id.clone(), finding.exploration()?))).collect()
}

/// Only the nodes and relationships on the path to `target`.
pub fn path_graph(walk: &Exploration, target: i64) -> Option<GraphData> {
    let path = walk.path_to(target).filter(|path| !path.is_empty())?;
    let mut ids: BTreeSet<i64> = path.iter().flat_map(|hop| [hop.from, hop.to]).collect();
    ids.insert(target);
    let edges: BTreeSet<i64> = path.iter().map(|hop| hop.edge).collect();
    Some(GraphData {
        nodes: walk.graph.nodes.iter().filter(|node| ids.contains(&node.id)).cloned().collect(),
        edges: walk.graph.edges.iter().filter(|edge| edges.contains(&edge.id)).cloned().collect(),
    })
}

type PluginFingerprint = Vec<(String, String, std::path::PathBuf, bool)>;

fn plugin_fingerprint() -> PluginFingerprint {
    let mut fp: PluginFingerprint = khonsu_core::plugin::list()
        .into_iter()
        .map(|info| {
            let approved = khonsu_core::plugin::approval_state(&info) == khonsu_core::plugin::ApprovalState::Approved;
            (info.id().to_string(), info.manifest.version.clone(), info.dir.clone(), approved)
        })
        .collect();
    fp.sort();
    fp
}

/// Cache `plugin_analysis::offered()` across calls while the set of installed & approved plugins
/// is unchanged, avoiding spawning every plugin's `describe` subprocess on every query or
/// page refresh.
fn cached_offered_analyses() -> Vec<Offered> {
    static CACHE: Mutex<Option<(PluginFingerprint, Vec<Offered>)>> = Mutex::new(None);
    let fingerprint = plugin_fingerprint();
    if let Ok(guard) = CACHE.lock() {
        if let Some((cached_fp, cached)) = guard.as_ref() {
            if *cached_fp == fingerprint {
                return cached.clone();
            }
        }
    }
    let offered = khonsu_core::plugin_analysis::offered();
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((fingerprint, offered.clone()));
    }
    offered
}

#[cfg(test)]
mod tests {
    use super::*;
    use khonsu_core::explore::Hop;
    use khonsu_core::plugin_analysis::Finding;
    use serde_json::Map;

    fn node(id: i64, name: &str) -> GraphNode {
        GraphNode {
            id,
            labels: vec!["N".into()],
            properties: Map::from_iter([("name".to_string(), json!(name))]),
        }
    }

    fn edge(id: i64, source: i64, target: i64) -> GraphEdge {
        GraphEdge {
            id,
            source,
            target,
            rel_type: "NEXT".into(),
            properties: Map::new(),
        }
    }

    fn hop(depth: u32, from: i64, to: i64, edge: i64) -> Hop {
        Hop {
            depth,
            from,
            to,
            edge,
            rel_type: "NEXT".into(),
            along: true,
        }
    }

    /// `a → b → c`, and `a → d` off to the side.
    fn walk() -> Exploration {
        Exploration {
            starts: vec![1],
            graph: GraphData {
                nodes: vec![node(1, "a"), node(2, "b"), node(3, "c"), node(4, "d")],
                edges: vec![edge(10, 1, 2), edge(11, 2, 3), edge(12, 1, 4)],
            },
            hops: vec![hop(1, 1, 2, 10), hop(1, 1, 4, 12), hop(2, 2, 3, 11)],
            depth_reached: 2,
            ..Exploration::default()
        }
    }

    fn offered() -> Offered {
        Offered {
            plugin: khonsu_core::plugin::PluginInfo {
                manifest: serde_json::from_value(json!({"id": "demo", "name": "Demo", "version": "1", "protocol": 1, "entry": ["demo"]})).unwrap(),
                dir: Default::default(),
                builtin: true,
            },
            info: serde_json::from_value(json!({
                "id": "links",
                "title": "Links",
                "subject_labels": ["Thing"],
                "verdicts": [{"id": "flagged", "title": "Flagged", "tone": "attention"}],
                "rules": [{"rule_id": "demo.rule", "title": "A rule", "statement": "It holds."}],
                "translations": {"zh": {"verdict.flagged": "\u{5df2}\u{6807}\u{8bb0}"}},
            }))
            .unwrap(),
        }
    }

    #[test]
    fn an_analysis_is_named_by_its_plugin_and_its_own_id() {
        assert_eq!(analysis_key(&offered()), "demo/links");
    }

    /// The window goes by what a plugin declares, so a label it never heard of
    /// is offered the same way as any other.
    #[test]
    fn an_analysis_is_offered_on_the_labels_it_declares_and_nothing_is_hard_coded() {
        let on = offered();
        assert!(on.applies_to(&["Thing".to_string()]));
        assert!(!on.applies_to(&["Instance".to_string()]));
        let mut sources = vec![("canvas.rs".to_string(), include_str!("canvas.rs").to_string())];
        let window = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/canvas");
        for entry in std::fs::read_dir(&window).expect("the canvas's TSX is beside the crate") {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.contains(".test.") || !(name.ends_with(".ts") || name.ends_with(".tsx")) {
                continue;
            }
            sources.push((name, std::fs::read_to_string(&path).unwrap()));
        }
        assert!(sources.len() > 3, "the canvas's sources were read: {}", window.display());
        for (name, source) in sources {
            let code = source.split("#[cfg(test)]").next().unwrap();
            for provider in ["aws.exposure", "\"Instance\"", "SecurityGroup", "potential_exposure"] {
                assert!(!code.contains(provider), "{name} names {provider}");
            }
        }
    }

    /// The window matches a finding to the selected node by the node's evidence ID.
    #[test]
    fn a_finding_names_its_resource_by_the_evidence_id_the_inspector_is_given() {
        let finding: Finding = serde_json::from_value(json!({
            "finding_id": "f", "rule_id": "demo.rule", "verdict": "flagged",
            "resource": "node:db", "resource_name": "db",
            "conditions": [], "unknowns": [], "assumptions": [],
            "path": null, "walk": null, "contributing": [], "evidence": [],
        }))
        .unwrap();
        let db = GraphNode {
            id: 8,
            labels: vec!["Thing".into()],
            properties: Map::from_iter([("khonsu_id".to_string(), json!("db"))]),
        };
        assert_eq!(evidence_view(&evidence::for_node(&db, &[])).id, finding.resource);
        assert_ne!(evidence_view(&evidence::for_node(&node(99, "elsewhere"), &[])).id, finding.resource);
    }

    /// A finding's hops are left out of its JSON, so the window gets its path as a walk beside it.
    #[test]
    fn a_findings_path_reaches_the_window_as_a_walk() {
        let mut finding: Finding = serde_json::from_value(json!({
            "finding_id": "f", "rule_id": "demo.rule", "verdict": "flagged",
            "resource": "node:db", "resource_name": "db",
            "conditions": [], "unknowns": [], "assumptions": [],
            "path": null, "walk": null, "contributing": [], "evidence": [],
        }))
        .unwrap();
        let plain = finding.clone();
        finding.finding_id = "with-path".into();
        finding.hops = vec![hop(1, 1, 2, 10), hop(2, 2, 3, 11)];
        finding.path_graph = path_graph(&walk(), 3).unwrap();
        let report = Report {
            plugin: "demo".into(),
            analysis: "links".into(),
            title: "Links".into(),
            claim: String::new(),
            order: String::new(),
            verdicts: vec![],
            rules: vec![],
            subjects: 1,
            summary: BTreeMap::new(),
            complete: true,
            sources: BTreeMap::new(),
            findings: vec![plain, finding],
        };
        let walks = finding_walks(&report);
        assert_eq!(walks.keys().collect::<Vec<_>>(), ["with-path"], "a finding without hops has no walk");
        let walk = &walks["with-path"];
        assert_eq!(walk.starts, [1]);
        assert_eq!(walk.hops.len(), 2);
        assert_eq!(walk.graph.nodes.len(), 3);
        assert!(serde_json::to_value(&report).unwrap()["findings"][1].get("hops").is_none());
    }

    #[test]
    fn evidence_rows_say_not_supplied_for_what_is_missing() {
        let record = evidence::for_node(&node(1, "by hand"), &[]);
        let rows = evidence_rows(&record);
        let value = |key: &str| rows.iter().find(|(row, _)| *row == key).unwrap().1.clone();
        assert_eq!(value("evidence.id"), Words::text("node-internal:1"));
        for key in ["evidence.source", "evidence.plugin", "evidence.written", "evidence.last_sync", "evidence.snapshot", "evidence.assertion"] {
            assert_eq!(value(key), Words::unknown(), "{key}");
        }
    }

    #[test]
    fn a_coverage_is_its_status_in_the_windows_words_and_the_run_as_it_is() {
        let coverage = SourceCoverage { run_id: "run-7".into(), status: RunStatus::Partial, gaps: vec![] };
        assert_eq!(coverage_text(&coverage), Words { key: Some("evidence.coverage.partial"), text: " (run-7)".into() });
        assert_eq!(confidence_text(Confidence::Inferred), Words::key("evidence.inferred"));
    }

    #[test]
    fn a_path_keeps_only_its_own_nodes_and_relationships() {
        let path = path_graph(&walk(), 3).unwrap();
        let ids: Vec<i64> = path.nodes.iter().map(|node| node.id).collect();
        let edges: Vec<i64> = path.edges.iter().map(|edge| edge.id).collect();
        assert_eq!(ids, [1, 2, 3]);
        assert_eq!(edges, [10, 11]);
        assert_eq!(explained_path(&walk(), 3), ["a -[NEXT]-> b", "b -[NEXT]-> c"]);

        assert!(path_graph(&walk(), 1).is_none(), "a start has no path to show");
        assert!(path_graph(&walk(), 99).is_none(), "not reached");
        assert!(explained_path(&walk(), 99).is_empty());
    }

    #[test]
    fn a_walk_request_takes_the_windows_names_and_keeps_the_engines_caps() {
        let request = walk_request(&json!({"starts": [7, 2], "direction": "in", "relTypes": ["CALLS"], "maxHops": 5})).unwrap();
        assert_eq!(request.starts, [7, 2]);
        assert_eq!(request.direction, Direction::In);
        assert_eq!(request.rel_types, ["CALLS"]);
        assert_eq!(request.max_hops, 5);
        assert_eq!(request.max_nodes, khonsu_core::explore::DEFAULT_MAX_NODES);
        assert!(walk_request(&json!({"starts": [1]})).is_err(), "a direction and hops must be given");
    }

    /// The window clamps hops itself (`app/src/canvas/explorer.ts`), by the engine's own limits.
    #[test]
    fn the_windows_hop_limits_are_the_engines() {
        let source = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/canvas/explorer.ts")).unwrap();
        assert!(source.contains(&format!("export const MAX_HOPS = {};", khonsu_core::explore::MAX_HOPS)));
        assert!(source.contains(&format!("export const DEFAULT_MAX_HOPS = {};", khonsu_core::explore::DEFAULT_MAX_HOPS)));
    }

    #[test]
    fn cancelling_reaches_only_the_run_with_that_token() {
        let (a, b) = (begin("a"), begin("b"));
        call("canvas.cancel", &json!({"token": "a"})).unwrap();
        assert!(a.load(Ordering::Relaxed) && !b.load(Ordering::Relaxed));
        end("a");
        end("b");
        call("canvas.cancel", &json!({"token": "a"})).unwrap();
    }
}
