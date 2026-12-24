//! `khonsu page check FILE --db GRAPH`: validate a page and run every query.
//!
//! As in DuckLocal: read, validate, then run each query read-only — the way
//! opening the page runs it — and compare every
//! block's columns with the ones the query returned. One run reports every
//! mistake it finds. A query in the ontology's words (`semantic.rs`) is
//! rewritten for this graph first; one the graph cannot answer fails here.
//!
//! HawDB results carry no declared column types, so a column's type is what
//! its values were: `number`, `text`, `boolean`, `node`, `relationship`,
//! `list`, `map`, `mixed`, or `null` when every value was NULL.

use std::collections::HashMap;
use std::path::Path;

use khonsu_core::semantic::Prepared;
use khonsu_core::{Graph, Language, QueryOptions, QueryResult};
use serde_json::{json, Map, Value as Json};

use crate::model::{self, Diagnostic, Note, Spec};

/// Rows a check reads per query: enough to judge types.
const CHECK_ROWS: usize = 200;

/// Why a check failed: `spec` for mistakes in the file (exit 2), `sql` for
/// queries the graph refused (exit 1), `io` for a file that could not be read.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckError {
    pub kind: &'static str,
    pub message: String,
}

impl CheckError {
    pub fn exit_code(&self) -> u8 {
        if self.kind == "spec" {
            2
        } else {
            1
        }
    }
}

fn located(path: &str, diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|d| format!("{path}:{}: {}", d.at.line, d.message))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The type a column's values have, as described in the module docs.
pub fn column_type(values: impl Iterator<Item = Json>) -> &'static str {
    let mut seen: Option<&'static str> = None;
    for value in values {
        let ty = match &value {
            Json::Null => continue,
            Json::Number(_) => "number",
            Json::String(_) => "text",
            Json::Bool(_) => "boolean",
            Json::Array(_) => "list",
            Json::Object(map) if map.contains_key("_id") && map.contains_key("labels") => "node",
            Json::Object(map) if map.contains_key("_id") && map.contains_key("source_id") => "relationship",
            Json::Object(_) => "map",
        };
        match seen {
            None => seen = Some(ty),
            Some(previous) if previous != ty => return "mixed",
            Some(_) => {}
        }
    }
    seen.unwrap_or("null")
}

/// `(name, type)` for every column of a result.
pub fn columns_of(result: &QueryResult) -> Vec<(String, String)> {
    result
        .columns
        .iter()
        .enumerate()
        .map(|(ix, name)| {
            let ty = column_type(result.rows.iter().map(|row| row.get(ix).cloned().unwrap_or(Json::Null)));
            (name.clone(), ty.to_string())
        })
        .collect()
}

/// What a page's `findings` blocks name, against the report's file.
fn check_report(page: &Path, spec: &Spec) -> Vec<Diagnostic> {
    let Some(file) = &spec.report else { return Vec::new() };
    let report = match crate::report::load(page, file) {
        Ok(report) => report,
        Err(message) => return vec![Diagnostic { at: spec.report_at, message }],
    };
    spec.blocks
        .iter()
        .flat_map(|block| crate::report::missing(&report, &block.only).into_iter().map(|id| Diagnostic { at: block.at, message: format!("findings {:?}: the report has no finding {id:?}", block.name) }))
        .collect()
}

pub fn check_file(file: &Path, graph: &mut Graph, summary: bool) -> Result<Json, CheckError> {
    let path = file.display().to_string();
    let source = std::fs::read_to_string(file).map_err(|e| CheckError {
        kind: "io",
        message: format!("{path}: {e}"),
    })?;
    check_source(&path, &source, graph, summary)
}

pub fn check_source(path: &str, source: &str, graph: &mut Graph, summary: bool) -> Result<Json, CheckError> {
    // A flawed page is still checked as far as it goes — its sound queries
    // run, their blocks' columns compared — so one run reports every mistake.
    let (spec, mut diagnostics) = model::read_partial(source);
    diagnostics.extend(check_report(Path::new(path), &spec));

    let mut failures = Vec::new();
    let mut results: HashMap<String, QueryResult> = HashMap::new();
    let mut columns: HashMap<String, Vec<(String, String)>> = HashMap::new();
    // What the semantic queries read: the library, and the graph's own labels and types.
    let mut prepared: HashMap<String, Prepared> = HashMap::new();
    let meaning = if crate::semantic::used(&spec) {
        match crate::semantic::library(Path::new(path), &spec) {
            Ok(library) => match graph.schema() {
                Ok(schema) => Some((library, schema)),
                Err(error) => {
                    failures.push(format!("{path}: the graph's schema: {}", error.message));
                    None
                }
            },
            Err(message) => {
                diagnostics.push(Diagnostic { at: spec.ontology_at, message });
                None
            }
        }
    } else {
        None
    };
    for query in &spec.queries {
        // Empty or writing queries already have their diagnostic; running
        // them would only say it again.
        if query.text.trim().is_empty() || model::writing_keyword(query.language, &query.text).is_some() {
            continue;
        }
        let mut text = query.text.as_str();
        if query.semantic {
            // Without a library or a schema nothing can be said of the query; that is already said.
            let Some((library, schema)) = &meaning else { continue };
            match crate::semantic::statement(library, schema, query) {
                Ok(Some(ready)) => text = &prepared.entry(query.name.clone()).or_insert(ready).statement,
                Ok(None) => {}
                Err(refused) => {
                    failures.push(format!("{path}:{}: query {:?}: {refused}", query.at.line, query.name));
                    continue;
                }
            }
        }
        match graph.run_read(query.language, text, &Map::new(), QueryOptions { max_rows: CHECK_ROWS }) {
            Ok(result) => {
                columns.insert(query.name.clone(), columns_of(&result));
                results.insert(query.name.clone(), result);
            }
            Err(error) => failures.push(format!("{path}:{}: query {:?}: {}", query.at.line, query.name, error.message)),
        }
    }

    // A graph block needs nodes or relationships to draw.
    for block in spec.blocks.iter().filter(|p| p.kind == "graph") {
        if let Some(result) = results.get(&block.query) {
            let draws = result.graph.as_ref().is_some_and(|g| !g.is_empty());
            let typed = columns
                .get(&block.query)
                .is_some_and(|cols| cols.iter().any(|(_, ty)| ty == "node" || ty == "relationship"));
            if !draws && !typed && result.row_count > 0 {
                diagnostics.push(Diagnostic {
                    at: block.at,
                    message: format!(
                        "graph {:?}: query {:?} returns no nodes or relationships; return them whole (RETURN a, r, b), not their properties",
                        block.name, block.query
                    ),
                });
            }
        }
    }

    let names = |query: &str| columns.get(query).map(|found| found.iter().map(|(name, _)| name.clone()).collect());
    diagnostics.extend(model::check_columns(&spec, &names));

    if !diagnostics.is_empty() {
        diagnostics.sort_by_key(|d| d.at.span.0);
        let mut message = located(path, &diagnostics);
        for failure in &failures {
            message.push('\n');
            message.push_str(failure);
        }
        return Err(CheckError { kind: "spec", message });
    }
    if !failures.is_empty() {
        return Err(CheckError {
            kind: "sql",
            message: failures.join("\n"),
        });
    }

    // Passing is not the same as showing something: a pattern that matches
    // nothing returns no rows and no error.
    let warnings: Vec<String> = spec
        .queries
        .iter()
        .filter(|q| results.get(&q.name).is_some_and(|r| r.row_count == 0))
        .map(|q| format!("{path}:{}: query {:?} returns no rows; its blocks will be empty", q.at.line, q.name))
        .collect();
    if summary {
        return Ok(json!({
            "file": path,
            "ok": true,
            "queries": spec.queries.len(),
            "blocks": spec.blocks.len(),
            "warnings": warnings,
        }));
    }
    Ok(json!({
        "file": path,
        "ok": true,
        "warnings": warnings,
        "queries": spec.queries.iter().map(|q| {
            let mut entry = json!({
                "name": q.name,
                "language": match q.language { Language::Cypher => "cypher", Language::Sql => "sql" },
                "line": q.at.line,
            });
            if let Some(ready) = prepared.get(&q.name) {
                entry["semantic"] = json!({"statement": ready.statement, "replacements": ready.replacements, "drafts": ready.drafts});
            }
            if let Some(result) = results.get(&q.name) {
                entry["rows"] = json!(result.row_count);
                entry["elapsed_ms"] = json!(result.elapsed_ms);
                entry["columns"] = json!(columns[&q.name].iter().map(|(name, ty)| json!({"name": name, "type": ty})).collect::<Vec<_>>());
                if let Some(graph) = &result.graph {
                    entry["graph"] = json!({"nodes": graph.nodes.len(), "relationships": graph.edges.len()});
                    // Counted on the rows a check reads, not the whole result.
                    if result.truncated {
                        entry["graph"]["sampled_rows"] = json!(result.rows.len());
                    }
                }
            }
            entry
        }).collect::<Vec<_>>(),
        "report": spec.report,
        "blocks": spec.blocks.iter().map(|p| {
            // Only what was written: a block's type has few of these.
            let mut entry = json!({"id": p.name, "type": p.kind, "lines": [p.at.line, p.end_line]});
            let said = [("title", &p.title), ("value", &p.value), ("caption", &p.caption), ("group", &p.group), ("labels", &p.labels), ("highlight", &p.highlight), ("tone", &p.tone)];
            for (key, value) in said {
                if let Some(value) = value {
                    entry[key] = json!(value);
                }
            }
            if !p.query.is_empty() {
                entry["query"] = json!(p.query);
            }
            if let Some(note) = &p.note {
                entry["note"] = match note {
                    Note::Text(words) => json!(words),
                    Note::Column(column) => json!({"column": column}),
                };
            }
            entry
        }).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn column_types_come_from_values() {
        assert_eq!(column_type([json!(1), Json::Null, json!(2.5)].into_iter()), "number");
        assert_eq!(column_type([json!("a"), json!(1)].into_iter()), "mixed");
        assert_eq!(column_type([Json::Null].into_iter()), "null");
        assert_eq!(column_type([json!({"_id": 1, "labels": ["A"]})].into_iter()), "node");
        assert_eq!(
            column_type([json!({"_id": 1, "type": "R", "source_id": 0, "target_id": 1})].into_iter()),
            "relationship"
        );
    }
}
