//! Running and explaining statements on the open graph, and a result as text.
//!
//! A result's cells are JSON. [`cell_text`] is how the grid shows one: nodes as `(:Label name #id)`,
//! relationships as `[:TYPE #id] a→b`. [`QueryResult`] is a result in the shape pages and charts
//! draw: named columns with a kind, and every cell as that text. HawDB results carry no column types, so
//! a column's kind is read off its values: all numbers → numeric, all ISO dates or times → temporal, all
//! booleans → boolean, anything else → text.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use khonsu_core::ontology::Library;
use khonsu_core::semantic::{self, Prepared};
use khonsu_core::settings::{self, HistoryEntry};
use khonsu_core::{util, Language};
use serde_json::{json, Value as Json};

use crate::{arg, db, error_json, error_of, json as to_json, unknown, Reply};

/// The last result of each query tab that asked for it to be kept (`query.run`'s `keep`), by the tab's
/// id: an export writes the values HawDB gave, not what survived the trip to the window and back.
static KEPT: Mutex<Option<HashMap<u64, Arc<khonsu_core::QueryResult>>>> = Mutex::new(None);

fn kept<T>(f: impl FnOnce(&mut HashMap<u64, Arc<khonsu_core::QueryResult>>) -> T) -> T {
    f(KEPT.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new))
}

/// A Cypher statement in the ontology's words, as it runs on the open graph: concepts and relationships
/// become the labels and types that hold them here, and the result is checked against the graph. Fails
/// with kind `not_investigable` when the graph holds nothing of a concept, `invalid_query` when the
/// statement cannot match.
fn prepared(language: Language, text: &str) -> Result<Prepared, String> {
    if language != Language::Cypher {
        return Err(error_of("usage", "only Cypher can be written in the ontology's words"));
    }
    let schema = db::schema().map_err(error_json)?;
    semantic::prepare(&Library::load(&[]), &schema, text).map_err(|refused| error_of(refused.kind(), refused))
}

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // {language, text, readOnly?, semantic?, keep?} → QueryResult with `cells`, each row's cells as
        // the grid's text. Recorded in the graph's history either way. `keep` is a tab's id: its result
        // stays here for `query.exportCsv` until the tab runs again or is forgotten. With `semantic` the
        // text is in the ontology's words (see `prepared`): it only reads, and the answer's `semantic`
        // holds the `statement` that ran and each replacement.
        "query.run" => {
            let language: Language = arg(args, "language")?;
            let text: String = arg(args, "text")?;
            let keep: Option<u64> = arg(args, "keep")?;
            let meaning = match arg::<Option<bool>>(args, "semantic")?.unwrap_or(false) {
                true => Some(prepared(language, &text)),
                false => None,
            };
            let result = match &meaning {
                Some(Ok(ready)) => db::run_read(language, &ready.statement, db::MAX_ROWS).map_err(error_json),
                Some(Err(refused)) => Err(refused.clone()),
                None if arg::<Option<bool>>(args, "readOnly")?.unwrap_or(false) => db::run_read(language, &text, db::MAX_ROWS).map_err(error_json),
                None => db::run(language, &text).map_err(error_json),
            };
            if let Some(graph) = db::current() {
                let _ = settings::push_history(HistoryEntry { language, text: text.trim().to_string(), graph: graph.path, at: util::unix_now(), ok: result.is_ok() });
            }
            if let Some(tab) = keep {
                kept(|results| results.remove(&tab));
            }
            let result = Arc::new(result?);
            let mut answer = to_json(&*result)?;
            if let Some(Ok(ready)) = &meaning {
                answer["semantic"] = to_json(ready)?;
            }
            answer["cells"] = json!(result.rows.iter().map(|row| row.iter().map(cell_text).collect::<Vec<_>>()).collect::<Vec<_>>());
            if let Some(tab) = keep {
                kept(|results| results.insert(tab, result));
            }
            Ok(answer)
        }
        // {language, text, maxRows?} → QueryResult; never writes and leaves no history (pages, samples).
        "query.read" => {
            let max_rows = arg::<Option<usize>>(args, "maxRows")?.unwrap_or(db::MAX_ROWS);
            to_json(&db::run_read(arg(args, "language")?, &arg::<String>(args, "text")?, max_rows).map_err(error_json)?)
        }
        // {language, text, semantic?} → the plan, of the rewritten statement when `semantic`.
        "query.explain" => {
            let language: Language = arg(args, "language")?;
            let mut text: String = arg(args, "text")?;
            if arg::<Option<bool>>(args, "semantic")?.unwrap_or(false) {
                text = prepared(language, &text)?.statement;
            }
            Ok(json!(db::explain(language, &text).map_err(error_json)?))
        }
        // {keep, path} → null. Writes the tab's kept result to `path` as CSV: every loaded row.
        "query.exportCsv" => {
            let tab: u64 = arg(args, "keep")?;
            let path: PathBuf = arg(args, "path")?;
            // A tab that shows a reopened investigation has rows of nothing: its file holds as much.
            let csv = match kept(|results| results.get(&tab).cloned()) {
                Some(result) => to_csv(&result.columns, &result.rows),
                None => to_csv(&[], &[]),
            };
            std::fs::write(&path, csv).map(|_| Json::Null).map_err(|e| e.to_string())
        }
        // {keep?} → null. Drops a tab's kept result (it closed), or with no `keep` every tab's (the graph changed).
        "query.forget" => {
            match arg::<Option<u64>>(args, "keep")? {
                Some(tab) => kept(|results| drop(results.remove(&tab))),
                None => kept(|results| results.clear()),
            }
            Ok(Json::Null)
        }
        _ => unknown(method),
    }
}

/// A cell as text: nodes as `(:Label name #id)`, relationships as
/// `[:TYPE #id] a→b`, everything else as JSON would print it.
pub fn cell_text(value: &Json) -> String {
    match value {
        Json::Null => "NULL".into(),
        Json::String(s) => s.clone(),
        Json::Object(map) => {
            let id = map.get("_id").and_then(Json::as_i64);
            if let (Some(id), Some(Json::Array(labels))) = (id, map.get("labels")) {
                let labels: Vec<&str> = labels.iter().filter_map(Json::as_str).collect();
                let caption = ["name", "title", "id", "key"]
                    .iter()
                    .find_map(|k| map.get(*k).filter(|v| !v.is_object() && !v.is_array() && !v.is_null()))
                    .map(|v| format!(" {}", v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
                    .unwrap_or_default();
                return format!("(:{}{caption} #{id})", labels.join(":"));
            }
            if let (Some(id), Some(Json::String(t))) = (id, map.get("type")) {
                if let (Some(s), Some(e)) = (map.get("source_id"), map.get("target_id")) {
                    return format!("[:{t} #{id}] {s}→{e}");
                }
            }
            value.to_string()
        }
        Json::Array(items) if !items.is_empty() && items.iter().all(Json::is_object) => {
            items.iter().map(cell_text).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// CSV of the grid's rows, cells as full JSON where they are not scalars.
pub fn to_csv(columns: &[String], rows: &[Vec<Json>]) -> String {
    fn escape(text: &str) -> String {
        if text.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_string()
        }
    }
    let mut out = columns.iter().map(|c| escape(c)).collect::<Vec<_>>().join(",");
    out.push('\n');
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .map(|v| match v {
                Json::Null => String::new(),
                Json::String(s) => escape(s),
                other => escape(&other.to_string()),
            })
            .collect();
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    Numeric,
    Text,
    Boolean,
    Temporal,
    Other,
}

#[derive(Clone, Debug)]
pub struct ColumnMeta {
    pub name: String,
    pub kind: ColumnKind,
}

#[derive(Clone, Debug)]
pub struct QueryResult {
    pub columns: Vec<ColumnMeta>,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
    /// The nodes and relationships the result holds, for `graph` plots.
    pub graph: Option<khonsu_core::GraphData>,
}

#[derive(Clone, Debug)]
pub enum QueryOutcome {
    Rows(QueryResult),
}

/// `2026-10-15`, `2026-10-15T08:30:00Z`, `2026-10-15 08:30`.
fn looks_temporal(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && (b.len() == 10 || matches!(b[10], b'T' | b' '))
}

fn kind_of(values: &[&Json]) -> ColumnKind {
    let present: Vec<&&Json> = values.iter().filter(|v| !v.is_null()).collect();
    if present.is_empty() {
        return ColumnKind::Other;
    }
    if present.iter().all(|v| v.is_number()) {
        ColumnKind::Numeric
    } else if present.iter().all(|v| v.is_boolean()) {
        ColumnKind::Boolean
    } else if present.iter().all(|v| v.as_str().is_some_and(looks_temporal)) {
        ColumnKind::Temporal
    } else {
        ColumnKind::Text
    }
}

/// Text for a cell; a NULL is `NULL`, as in the grid.
pub fn cell(value: &Json) -> String {
    match value {
        Json::Null => "NULL".into(),
        Json::Number(n) => n.to_string(),
        other => cell_text(other),
    }
}

impl From<&khonsu_core::QueryResult> for QueryResult {
    fn from(result: &khonsu_core::QueryResult) -> Self {
        let columns = result
            .columns
            .iter()
            .enumerate()
            .map(|(ix, name)| {
                let values: Vec<&Json> = result.rows.iter().filter_map(|r| r.get(ix)).collect();
                ColumnMeta {
                    name: name.clone(),
                    kind: kind_of(&values),
                }
            })
            .collect();
        Self {
            columns,
            rows: result.rows.iter().map(|row| row.iter().map(cell).collect()).collect(),
            truncated: result.truncated,
            graph: result.graph.clone(),
        }
    }
}

/// Run a page query on the window's graph. Read-only in the engine: a page is a file someone
/// may have sent, and the window holds the graph open for writing.
pub fn run(language: Language, text: &str) -> anyhow::Result<QueryOutcome> {
    let result = db::run_read(language, text, db::MAX_ROWS).map_err(|e| anyhow::anyhow!(e.message))?;
    Ok(QueryOutcome::Rows(QueryResult::from(&result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kinds_come_from_values() {
        assert_eq!(kind_of(&[&json!(1), &Json::Null, &json!(2.5)]), ColumnKind::Numeric);
        assert_eq!(kind_of(&[&json!("2026-10-15"), &json!("2026-10-16T08:00:00Z")]), ColumnKind::Temporal);
        assert_eq!(kind_of(&[&json!("web"), &json!("2026-10-15")]), ColumnKind::Text);
        assert_eq!(kind_of(&[&json!(true)]), ColumnKind::Boolean);
        assert_eq!(kind_of(&[&Json::Null]), ColumnKind::Other);
    }

    #[test]
    fn nodes_and_relationships_read_as_patterns() {
        assert_eq!(cell_text(&json!({"_id": 7, "labels": ["Person"], "name": "Ada"})), "(:Person Ada #7)");
        assert_eq!(cell_text(&json!({"_id": 7, "labels": ["A", "B"], "age": 3})), "(:A:B #7)");
        assert_eq!(cell_text(&json!({"_id": 3, "type": "KNOWS", "source_id": 1, "target_id": 2})), "[:KNOWS #3] 1→2");
        assert_eq!(cell_text(&Json::Null), "NULL");
        assert_eq!(cell_text(&json!(1.0)), "1.0");
        assert_eq!(cell_text(&json!([{"_id": 1, "labels": ["A"]}, {"_id": 2, "labels": ["B"]}])), "(:A #1), (:B #2)");
        assert_eq!(cell_text(&json!([1, 2])), "[1,2]");
    }

    #[test]
    fn csv_quotes_what_would_break_a_line() {
        let csv = to_csv(&["a".into(), "b,c".into()], &[vec![json!("say \"hi\""), Json::Null], vec![json!(1.5), json!({"k": "v"})]]);
        assert_eq!(csv, "a,\"b,c\"\n\"say \"\"hi\"\"\",\n1.5,\"{\"\"k\"\":\"\"v\"\"}\"\n");
    }
}
