//! The only module that talks to HawDB directly.
//!
//! Keeping engine access here means a HawDB upgrade touches one file.

use crate::lock::{self, LockError, LockOwner, ReaderLock, WriterLock};
use crate::result::{GraphCollector, GraphData, QueryResult};
use crate::schema::{self, GraphSchema};
use hawdb::store::{GraphMutation, KernelWriteBatch, MatchedRelationshipCreate, NodeSetAssignment, NodeSetValue, PropertyFilter};
use hawdb::{Database, DatabaseConfig, HawDBError, RecoveryMode, Value};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Mutations per kernel write batch, well under HawDB's 100,000 limit.
const KERNEL_BATCH: usize = 1000;
/// Preserve KhonsuGraph's read ceiling across HawDB releases. Since 0.10,
/// the engine's default session policy has no row-count limit.
const MAX_READ_RESULT_ROWS: usize = 100_000;

/// A property value written to or read back for merging, kept independent of
/// HawDB's internal value enum so engine upgrades stay inside this module and
/// `Debug`-based property hashes remain stable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PropValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    List(Vec<PropValue>),
    Map(BTreeMap<String, PropValue>),
}

impl PropValue {
    pub(crate) fn from_json(json: &Json) -> Self {
        match json {
            Json::Null => Self::Null,
            Json::Bool(b) => Self::Bool(*b),
            Json::Number(n) => match n.as_i64() {
                Some(i) => Self::Int(i),
                None => Self::Float(n.as_f64().unwrap_or(f64::NAN)),
            },
            Json::String(s) => Self::String(s.clone()),
            Json::Array(items) => Self::List(items.iter().map(Self::from_json).collect()),
            Json::Object(map) => Self::Map(map.iter().map(|(k, v)| (k.clone(), Self::from_json(v))).collect()),
        }
    }

    fn to_hawdb(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(i) => Value::Int(*i),
            Self::Float(f) => Value::Float(*f),
            Self::String(s) => Value::String(s.clone()),
            Self::List(items) => Value::List(items.iter().map(Self::to_hawdb).collect()),
            Self::Map(map) => Value::Map(map.iter().map(|(k, v)| (k.clone(), v.to_hawdb())).collect()),
        }
    }
}

/// A node to upsert: its label, the key it is matched on, and the properties
/// to set whether it was created or found.
pub(crate) struct NodeUpsert {
    pub label: String,
    /// Its internal ID, if it's known to exist.
    pub id: Option<i64>,
    pub key: (String, PropValue),
    pub set: BTreeMap<String, PropValue>,
}

/// A relationship to create between two nodes known by internal ID.
pub(crate) struct RelationshipCreate {
    pub source_label: String,
    pub source: i64,
    pub rel_type: String,
    pub target_label: String,
    pub target: i64,
    pub properties: BTreeMap<String, PropValue>,
}

/// A file every HawDB project directory contains once created.
const HAWDB_MANIFEST: &str = "manifest.hawdb";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Cypher,
    Sql,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("{}", locked_message(.0))]
    Locked(Option<LockOwner>),
    #[error("{0} is not a HawDB graph directory (no {HAWDB_MANIFEST})")]
    NotAGraph(PathBuf),
    #[error("{0} already exists and is not empty; choose an empty or new directory")]
    NotEmpty(PathBuf),
    #[error("{0} does not exist")]
    Missing(PathBuf),
    /// Written by a HawDB before 0.46, whose formats the pinned HawDB rejects
    /// and does not migrate; `graph rebuild` makes it again from its data sources.
    #[error("{} was written by an older HawDB (before 0.46), which HawDB {} cannot read. Rebuild it from its data sources with `khonsu graph rebuild --db {}`; the old files are kept beside it", .0.display(), crate::HAWDB_VERSION, .0.display())]
    OldFormat(PathBuf),
    #[error("cannot open graph: {message}")]
    Engine { message: String, hint: Option<String> },
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

fn locked_message(owner: &Option<LockOwner>) -> String {
    match owner {
        Some(owner) => format!(
            "the graph is open in {} (pid {}) since {}. HawDB allows one process per graph directory, so close it there first",
            owner.program,
            owner.pid,
            crate::util::format_unix_time(owner.since)
        ),
        None => "the graph is open in another process. HawDB allows one process per graph directory, so close it there first".into(),
    }
}

/// A query failure, with the source position when HawDB reports one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct QueryError {
    /// HawDB's error category: parse, semantic, execution, read_budget, ...
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

impl QueryError {
    pub(crate) fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            line: None,
            column: None,
        }
    }
}

impl From<HawDBError> for QueryError {
    fn from(err: HawDBError) -> Self {
        let kind = match &err {
            HawDBError::Parse(_) => "parse",
            HawDBError::Semantic(_) => "semantic",
            HawDBError::Execution(_) => "execution",
            HawDBError::ReadBudgetExceeded(_) => "read_budget",
            HawDBError::TransactionConflict { .. } => "conflict",
            HawDBError::CapabilityUnavailable { .. } => "capability",
            HawDBError::BranchBusy { .. } => "busy",
            HawDBError::Storage(_) | HawDBError::StorageIntegrity(_) | HawDBError::FileDescriptors(_) => "storage",
            _ => "engine",
        };
        let message = err.to_string();
        // A write on a read-only database is the same refusal as
        // `ensure_writable`'s, which names the kind callers act on.
        if message.contains("opened in read-only mode") {
            return Self::new("read_only", "the query writes, but the graph is open read-only");
        }
        // The same refusal from a read transaction (`Graph::run_read`).
        if READ_TRANSACTION_REFUSALS.iter().any(|refusal| message.contains(refusal)) {
            return Self::new("read_only", "the query writes, but it was run read-only");
        }
        let (line, column) = error_position(&message);
        Self {
            kind: kind.into(),
            message,
            line,
            column,
        }
    }
}

impl QueryError {
    /// HawDB's SQL parser (0.26 on) reports `at bytes A..B` instead of a line
    /// and column; work those out from the text it was given, `ran`, which
    /// sits inside what the person wrote, `written`.
    fn located_in(mut self, written: &str, ran: &str) -> Self {
        if self.line.is_none() {
            if let Some(byte) = byte_offset(&self.message) {
                let lead = written.len() - written.trim_start().len();
                if let Some((line, column)) = line_and_column(written, lead + byte.min(ran.len())) {
                    (self.line, self.column) = (Some(line), Some(column));
                }
            }
        }
        self
    }
}

/// What HawDB says when a read transaction is given a statement that writes.
/// Cypher, then CHECKPOINT and SET of a system variable, then SQL.
const READ_TRANSACTION_REFUSALS: &[&str] = &[
    "read transaction query must not be a mutation",
    "is not allowed inside a read transaction",
    "relational query entrypoint requires SELECT",
];

/// The start of `at bytes A..B` in an error message.
fn byte_offset(message: &str) -> Option<usize> {
    let start = message.find("at bytes ")? + "at bytes ".len();
    message[start..].split("..").next()?.trim().parse().ok()
}

/// 1-based line and column (in characters) of a byte offset in `text`.
fn line_and_column(text: &str, byte: usize) -> Option<(u32, u32)> {
    let before = text.get(..byte)?;
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    Some((line as u32, column as u32))
}

/// Extracts `line N column M` (Cypher) or `Line: N, Column: M` (SQL).
pub fn error_position(message: &str) -> (Option<u32>, Option<u32>) {
    let lower = message.to_ascii_lowercase();
    let number_after = |key: &str| -> Option<u32> {
        let start = lower.find(key)? + key.len();
        let digits: String = lower[start..]
            .trim_start_matches([':', ' '])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    };
    (number_after("line"), number_after("column"))
}

#[derive(Debug, Clone, Copy)]
pub struct QueryOptions {
    /// Rows kept in the result; the rest are dropped and `truncated` is set.
    pub max_rows: usize,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self { max_rows: 1000 }
    }
}

#[allow(dead_code)]
enum GraphLock {
    Read(ReaderLock),
    Write(WriterLock),
}

/// An open HawDB graph directory.
pub struct Graph {
    db: Database,
    path: PathBuf,
    mode: AccessMode,
    // Dropped after `db`, so the lock outlives the engine handle.
    _lock: Option<GraphLock>,
}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph").field("path", &self.path).field("mode", &self.mode).finish()
    }
}

/// True when `path` looks like an existing HawDB graph.
pub fn is_graph_dir(path: &Path) -> bool {
    path.join(HAWDB_MANIFEST).is_file()
}

/// Whether the graph at `path` is in the project format HawDB 0.8–0.11
/// wrote, which 0.12 rejects ("unknown or incomplete project identity
/// header") with no migration: HawDB keeps no compatibility for it.
pub fn is_old_format(path: &Path) -> bool {
    std::fs::read(path.join(HAWDB_MANIFEST)).is_ok_and(|bytes| bytes.starts_with(b"HAWDB_BRANCH_PROJECT_V1\n"))
}

fn graph_contents(path: &Path) -> std::io::Result<impl Iterator<Item = std::io::Result<fs::DirEntry>>> {
    Ok(fs::read_dir(path)?.filter(|entry| {
        entry.as_ref().map_or(true, |entry| {
            let name = entry.file_name();
            name != lock::LOCK_FILE && name != lock::OWNER_FILE
        })
    }))
}

impl Graph {
    /// Opens an existing graph. `program` names this process in lock messages.
    pub fn open(path: impl AsRef<Path>, mode: AccessMode, program: &str) -> Result<Self, OpenError> {
        let path = path.as_ref();
        if !path.exists() {
            return Err(OpenError::Missing(path.to_path_buf()));
        }
        if !is_graph_dir(path) {
            return Err(OpenError::NotAGraph(path.to_path_buf()));
        }
        if is_old_format(path) {
            return Err(OpenError::OldFormat(normalize_path(path)));
        }
        let mut graph = Self::open_inner(path, mode, program)?;
        // HawDB reads storage on the first statement, and only then refuses
        // an older format: 0.25 reads no relational codec 0.12–0.24 wrote,
        // 0.31 no graph 0.25–0.29 wrote, and 0.46 (persistent format
        // version 10) none before it.
        // Other failures are left for the queries that follow to report.
        if let Err(HawDBError::UnsupportedStorageFormat(_)) = graph.db.query_sql("SELECT 1") {
            return Err(OpenError::OldFormat(graph.path));
        }
        Ok(graph)
    }

    /// Creates a new, empty graph in a new or empty directory.
    pub fn create(path: impl AsRef<Path>, program: &str) -> Result<Self, OpenError> {
        let path = path.as_ref();
        if path.exists() && graph_contents(path)?.next().transpose()?.is_some() {
            return Err(OpenError::NotEmpty(path.to_path_buf()));
        }
        fs::create_dir_all(path)?;
        let norm = normalize_path(path);
        let lock = WriterLock::acquire(&norm, program).map_err(|err| match err {
            LockError::Held(owner) => OpenError::Locked(owner),
            LockError::Io(err) => OpenError::Io(err),
        })?;
        // Re-check emptiness under the writer lock in case another process
        // initialized the directory and released its lock before we acquired it.
        if graph_contents(&norm)?.next().transpose()?.is_some() {
            return Err(OpenError::NotEmpty(path.to_path_buf()));
        }
        let db = Self::open_database(&norm, AccessMode::ReadWrite).inspect_err(|err| {
            if matches!(err, OpenError::Locked(_)) {
                return;
            }
            // Keep the lock held throughout cleanup. A later creator can reuse
            // the directory with the same lock file.
            for entry in graph_contents(&norm).into_iter().flatten().flatten() {
                let _ = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    fs::remove_dir_all(entry.path())
                } else {
                    fs::remove_file(entry.path())
                };
            }
        })?;
        Ok(Self {
            db,
            path: norm,
            mode: AccessMode::ReadWrite,
            _lock: Some(GraphLock::Write(lock)),
        })
    }

    fn open_inner(path: &Path, mode: AccessMode, program: &str) -> Result<Self, OpenError> {
        let path = normalize_path(path);
        let lock = match mode {
            AccessMode::ReadWrite => Some(GraphLock::Write(WriterLock::acquire(&path, program).map_err(|err| match err {
                LockError::Held(owner) => OpenError::Locked(owner),
                LockError::Io(err) => OpenError::Io(err),
            })?)),
            AccessMode::ReadOnly => ReaderLock::acquire(&path)
                .map_err(|err| match err {
                    LockError::Held(owner) => OpenError::Locked(owner),
                    LockError::Io(err) => OpenError::Io(err),
                })?
                .map(GraphLock::Read),
        };
        let db = Self::open_database(&path, mode)?;
        Ok(Self { db, path, mode, _lock: lock })
    }

    fn open_database(path: &Path, mode: AccessMode) -> Result<Database, OpenError> {
        crate::compression::install();
        let config = DatabaseConfig {
            read_only: mode == AccessMode::ReadOnly,
            // HawDB 0.20+ repairs a torn WAL tail on open by default, which
            // needs a writer; a read-only open must ask for strict replay.
            recovery_mode: match mode {
                AccessMode::ReadOnly => RecoveryMode::Strict,
                AccessMode::ReadWrite => RecoveryMode::default(),
            },
            max_read_result_rows: Some(MAX_READ_RESULT_ROWS),
            namespace_durability_anchor: if cfg!(windows) { durability_anchor(path, dirs::home_dir().as_deref()) } else { None },
            ..DatabaseConfig::default()
        };
        Database::open_with_config(path, config).map_err(|err| open_failure(path, err))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> AccessMode {
        self.mode
    }

    /// Runs a statement with the access the graph was opened with: it may
    /// write when that is read-write.
    pub fn run(
        &mut self,
        language: Language,
        text: &str,
        params: &Map<String, Json>,
        options: QueryOptions,
    ) -> Result<QueryResult, QueryError> {
        self.run_as(false, language, text, params, options)
    }

    /// Runs a statement that may only read, whatever the graph was opened
    /// with. It runs in a HawDB read transaction, over a snapshot with no
    /// writer, so a statement that writes is refused (kind `read_only`) by the
    /// engine and not by anything that reads the text. Pages, checks and
    /// commands that come through the window run here.
    pub fn run_read(
        &mut self,
        language: Language,
        text: &str,
        params: &Map<String, Json>,
        options: QueryOptions,
    ) -> Result<QueryResult, QueryError> {
        self.run_as(true, language, text, params, options)
    }

    fn run_as(
        &mut self,
        read_only: bool,
        language: Language,
        text: &str,
        params: &Map<String, Json>,
        options: QueryOptions,
    ) -> Result<QueryResult, QueryError> {
        let written = text;
        let text = text.trim().trim_end_matches(';').trim();
        if text.is_empty() {
            return Err(QueryError::new("parse", "the query is empty"));
        }
        if starts_with_keyword(text, "EXPLAIN") {
            let rest = text["EXPLAIN".len()..].trim_start();
            if language == Language::Cypher || !starts_with_keyword(rest, "ANALYZE") {
                let plan = self.explain(language, rest)?;
                return Ok(plan_result(&plan));
            }
        }
        let params = json_params(params);
        let started = Instant::now();
        let output = match (read_only, language) {
            (false, Language::Cypher) => self.db.query_with_params(text, &params),
            (false, Language::Sql) => self.db.query_sql_with_params(text, &positional(params)),
            (true, Language::Cypher) => self.db.begin_read_transaction().and_then(|mut tx| tx.query_with_params(text, &params)),
            (true, Language::Sql) => self.db.begin_read_transaction().and_then(|tx| tx.query_sql_with_params(text, &positional(params))),
        }
        .map_err(|err| QueryError::from(err).located_in(written, text))?;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let mut columns: Vec<String> = output.schema().columns().iter().map(|c| c.to_string()).collect();
        let row_count = output.value_rows().count();
        let mut collector = GraphCollector::default();
        let mut rows: Vec<Vec<Json>> = output
            .value_rows()
            .take(options.max_rows)
            .map(|row| {
                row.iter()
                    .map(|value| {
                        let json = value_to_json(value);
                        collector.visit(&json);
                        json
                    })
                    .collect()
            })
            .collect();
        // HawDB sorts Cypher columns by name, and names none when no row
        // matched; give them the RETURN order either way.
        if language == Language::Cypher {
            if let Some(wanted) = crate::cypher_columns::return_columns(text) {
                if columns.is_empty() && rows.is_empty() && !wanted.iter().any(|c| c == "*") {
                    columns = wanted;
                } else {
                    crate::cypher_columns::reorder(&mut columns, &mut rows, &wanted);
                }
            }
        }
        Ok(QueryResult {
            columns,
            truncated: rows.len() < row_count,
            row_count,
            rows,
            elapsed_ms,
            graph: collector.finish(),
        })
    }

    /// The physical plan HawDB chose, as its EXPLAIN table.
    pub fn explain(&mut self, language: Language, text: &str) -> Result<String, QueryError> {
        let text = text.trim().trim_end_matches(';').trim();
        match language {
            Language::Cypher => Ok(self.db.explain_query(text)?.to_string()),
            Language::Sql => {
                let output = self.db.query_sql(&format!("EXPLAIN {text}"))?;
                let mut plan = String::new();
                for row in output.value_rows() {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|v| match v.clone() {
                            Value::String(s) => s,
                            other => value_to_json(&other).to_string(),
                        })
                        .collect();
                    plan.push_str(&cells.join("  "));
                    plan.push('\n');
                }
                Ok(plan)
            }
        }
    }

    pub fn schema(&mut self) -> Result<GraphSchema, QueryError> {
        schema::load(self)
    }

    /// Nodes by internal ID, for edge endpoints the result did not include.
    pub fn nodes_by_id(&mut self, ids: &[i64]) -> Result<GraphData, QueryError> {
        let mut collector = GraphCollector::default();
        for id in ids {
            let output = self
                .db
                .query_with_params("MATCH (n) WHERE id(n) = $id RETURN n", &BTreeMap::from([("id".to_string(), Value::Int(*id))]))?;
            for row in output.value_rows() {
                row.iter().for_each(|v| collector.visit(&value_to_json(v)));
            }
        }
        Ok(collector.finish().unwrap_or_default())
    }

    /// A node, its relationships in both directions and their other endpoints.
    pub fn neighbors(&mut self, id: i64, limit: usize) -> Result<GraphData, QueryError> {
        let query = format!("MATCH (n)-[r]-(m) WHERE id(n) = $id RETURN n, r, m LIMIT {limit}");
        let output = self.db.query_with_params(&query, &BTreeMap::from([("id".to_string(), Value::Int(id))]))?;
        let mut collector = GraphCollector::default();
        for row in output.value_rows() {
            row.iter().for_each(|v| collector.visit(&value_to_json(v)));
        }
        let mut data = collector.finish().unwrap_or_default();
        if data.nodes.is_empty() {
            data = self.nodes_by_id(&[id])?;
        }
        Ok(data)
    }

    /// Runs a parameterized Cypher statement that reads and returns JSON rows.
    /// Walks, evidence, saved investigations and analyses build their text
    /// from names that come from outside (a relationship type on a command
    /// line, a label a plugin asked for), so it runs in a read transaction:
    /// whatever the text says, it cannot write.
    pub(crate) fn raw_cypher(&mut self, text: &str, params: &Map<String, Json>) -> Result<Vec<Vec<Json>>, QueryError> {
        let output = self.db.begin_read_transaction()?.query_with_params(text, &json_params(params))?;
        Ok(output.value_rows().map(|row| row.iter().map(value_to_json).collect()).collect())
    }

    /// Runs a parameterized Cypher statement and returns JSON rows keyed by
    /// column name: HawDB sorts Cypher columns by name, not in `RETURN` order.
    /// The merge writer pages through a graph with this, so it keeps the
    /// database's plan cache, which a read transaction would not.
    pub(crate) fn raw_cypher_named(&mut self, text: &str, params: &Map<String, Json>) -> Result<Vec<Map<String, Json>>, QueryError> {
        let output = self.db.query_with_params(text, &json_params(params))?;
        let columns: Vec<String> = output.schema().columns().iter().map(|c| c.to_string()).collect();
        Ok(output
            .value_rows()
            .map(|row| columns.iter().cloned().zip(row.iter().map(value_to_json)).collect())
            .collect())
    }

    /// Runs SQL that reads and returns JSON rows keyed by column name.
    pub(crate) fn raw_sql(&mut self, text: &str) -> Result<Vec<Map<String, Json>>, QueryError> {
        let output = self.db.begin_read_transaction()?.query_sql(text)?;
        let columns: Vec<String> = output.schema().columns().iter().map(|c| c.to_string()).collect();
        Ok(output
            .value_rows()
            .map(|row| columns.iter().cloned().zip(row.iter().map(value_to_json)).collect())
            .collect())
    }

    /// Upserts nodes by one key property, in kernel write batches: no Cypher
    /// to parse or plan per node. Every property in `set` is written on create
    /// and on match alike.
    pub(crate) fn merge_nodes(&mut self, nodes: Vec<NodeUpsert>) -> Result<(), QueryError> {
        self.ensure_writable()?;
        for chunk in nodes.chunks(KERNEL_BATCH) {
            let graph = chunk
                .iter()
                .map(|node| {
                    let assignments = node
                        .set
                        .iter()
                        .map(|(property, value)| NodeSetAssignment {
                            property: property.clone(),
                            value: NodeSetValue::Value(value.to_hawdb()),
                        })
                        .collect();
                    // By ID where it's known. A MERGE on a graph of 100,000 nodes has
                    // been seen not to find the node it was updating, and to add another.
                    match node.id {
                        Some(id) => GraphMutation::SetNodeProperties {
                            label: node.label.clone(),
                            filter: Some(PropertyFilter::IdEq { value: Value::Int(id) }),
                            assignments,
                        },
                        None => GraphMutation::MergeNode {
                            label: node.label.clone(),
                            match_properties: BTreeMap::from([(node.key.0.clone(), node.key.1.to_hawdb())]),
                            on_create_properties: BTreeMap::new(),
                            on_match_assignments: Vec::new(),
                            post_merge_assignments: assignments,
                        },
                    }
                })
                .collect();
            self.db.commit_kernel_write_batch(KernelWriteBatch {
                graph,
                ..KernelWriteBatch::default()
            })?;
        }
        Ok(())
    }

    /// Creates relationships between nodes given by internal ID.
    pub(crate) fn create_relationships(&mut self, relationships: Vec<RelationshipCreate>) -> Result<(), QueryError> {
        self.ensure_writable()?;
        for chunk in relationships.chunks(KERNEL_BATCH) {
            let graph = chunk
                .iter()
                .map(|rel| {
                    GraphMutation::CreateRelationshipsBetweenMatches(MatchedRelationshipCreate {
                        source_label: rel.source_label.clone(),
                        source_filter: Some(PropertyFilter::IdEq { value: Value::Int(rel.source) }),
                        rel_type: rel.rel_type.clone(),
                        rel_properties: rel.properties.iter().map(|(k, v)| (k.clone(), v.to_hawdb())).collect(),
                        target_label: rel.target_label.clone(),
                        target_filter: Some(PropertyFilter::IdEq { value: Value::Int(rel.target) }),
                    })
                })
                .collect();
            self.db.commit_kernel_write_batch(KernelWriteBatch {
                graph,
                ..KernelWriteBatch::default()
            })?;
        }
        Ok(())
    }

    /// Deletes nodes of `label` by internal ID, with their relationships. Matching
    /// them any other way counts the whole label against HawDB's 100,000-row limit.
    pub(crate) fn delete_nodes(&mut self, label: &str, ids: &[i64]) -> Result<(), QueryError> {
        self.ensure_writable()?;
        for chunk in ids.chunks(KERNEL_BATCH) {
            self.db.commit_kernel_write_batch(KernelWriteBatch {
                graph: vec![GraphMutation::DeleteNode {
                    label: label.to_string(),
                    filter: Some(PropertyFilter::IdIn { values: chunk.iter().map(|id| Value::Int(*id)).collect() }),
                    detach: true,
                }],
                ..KernelWriteBatch::default()
            })?;
        }
        Ok(())
    }

    /// Deletes relationships of one pattern, given as (relationship, source node)
    /// internal IDs. The source IDs are what keep the source label out of the limit.
    pub(crate) fn delete_relationships(&mut self, source_label: &str, rel_type: &str, target_label: &str, ids: &[(i64, i64)]) -> Result<(), QueryError> {
        self.ensure_writable()?;
        for chunk in ids.chunks(KERNEL_BATCH) {
            self.db.commit_kernel_write_batch(KernelWriteBatch {
                graph: vec![GraphMutation::DeleteRelationship {
                    source_label: source_label.to_string(),
                    filter: Some(PropertyFilter::IdIn { values: chunk.iter().map(|(_, source)| Value::Int(*source)).collect() }),
                    rel_type: rel_type.to_string(),
                    target_label: target_label.to_string(),
                    target_filter: None,
                    rel_filter: Some(PropertyFilter::IdIn { values: chunk.iter().map(|(id, _)| Value::Int(*id)).collect() }),
                }],
                ..KernelWriteBatch::default()
            })?;
        }
        Ok(())
    }

    /// Publishes what has been written. Left to itself, HawDB does this during the
    /// next read, which took 14 minutes on a graph of 250,000 relationships.
    pub(crate) fn checkpoint(&mut self) -> Result<(), QueryError> {
        self.ensure_writable()?;
        self.db.checkpoint()?;
        Ok(())
    }

    fn ensure_writable(&self) -> Result<(), QueryError> {
        if self.mode == AccessMode::ReadOnly {
            return Err(QueryError::new("read_only", "the graph is open read-only"));
        }
        Ok(())
    }

    /// Runs `statements` in one transaction; nothing is written if one fails.
    pub(crate) fn write_batch(&mut self, statements: &[(String, Map<String, Json>)]) -> Result<Vec<Vec<Vec<Json>>>, QueryError> {
        if self.mode == AccessMode::ReadOnly {
            return Err(QueryError::new("read_only", "the graph is open read-only"));
        }
        let mut tx = self.db.begin_transaction()?;
        let mut results = Vec::with_capacity(statements.len());
        for (text, params) in statements {
            let output = tx.query_with_params(text, &json_params(params))?;
            results.push(output.value_rows().map(|row| row.iter().map(value_to_json).collect()).collect());
        }
        tx.commit()?;
        Ok(results)
    }
}

fn value_to_json(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Json::Number)
            // NaN and infinities have no JSON number form.
            .unwrap_or_else(|| Json::String(f.to_string())),
        Value::String(s) => Json::String(s.clone()),
        // Widen through the shortest f32 decimal so 0.1 stays 0.1, not 0.10000000149011612.
        Value::Vector(vector) => Json::Array(
            vector
                .as_ref()
                .coordinates()
                .map(|coordinate| Json::from(coordinate.to_string().parse::<f64>().unwrap_or(f64::from(coordinate))))
                .collect(),
        ),
        Value::Binary(bytes) => {
            let mut hex = String::with_capacity(2 + bytes.len() * 2);
            hex.push_str("\\x");
            for byte in bytes {
                hex.push_str(&format!("{byte:02x}"));
            }
            Json::String(hex)
        }
        Value::Uuid(uuid) => Json::String(uuid.to_string()),
        Value::List(items) => Json::Array(items.iter().map(value_to_json).collect()),
        Value::Map(map) => {
            // A node or relationship. HawDB has no way to take a property off
            // one, and keeps a property set to null as a null; in a property
            // graph that is a property it no longer has, so it is not listed.
            let record = map.contains_key("_id");
            Json::Object(map.iter().filter(|(_, v)| !(record && matches!(v, Value::Null))).map(|(k, v)| (k.clone(), value_to_json(v))).collect())
        }
        // JSON has no temporal type; HawDB prints these in ISO 8601.
        Value::Date(_) | Value::LocalTime(_) | Value::LocalDateTime(_) | Value::DateTime(_) | Value::Duration(_) => {
            Json::String(value.to_string())
        }
        // SQL literals, DECIMAL columns and their sums are exact decimals since
        // 0.25. A number keeps them chartable; one that a double cannot hold
        // exactly stays text, rather than losing digits without a word.
        Value::Decimal(decimal) => {
            let text = decimal.to_string();
            text.parse::<f64>()
                .ok()
                .filter(|float| float.is_finite() && same_decimal(decimal, &float.to_string()))
                .and_then(serde_json::Number::from_f64)
                .map(Json::Number)
                .unwrap_or(Json::String(text))
        }
    }
}

/// Whether `text` parses to the same number as `decimal`; HawDB compares
/// decimals by value, so 25.00 and 25 are the same.
fn same_decimal<D: std::str::FromStr + PartialEq>(decimal: &D, text: &str) -> bool {
    text.parse::<D>().is_ok_and(|parsed| parsed == *decimal)
}

/// Converts a JSON parameter into a HawDB value. Integral numbers become
/// `Int`, other numbers `Float`.
fn json_to_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(json_to_value).collect()),
        Json::Object(map) => Value::Map(map.iter().map(|(k, v)| (k.clone(), json_to_value(v))).collect()),
    }
}

fn json_params(params: &Map<String, Json>) -> BTreeMap<String, Value> {
    params.iter().map(|(k, v)| (k.clone(), json_to_value(v))).collect()
}

/// SQL takes `$1, $2, ...`; parameters are given as `{"1": .., "2": ..}`.
fn positional(params: BTreeMap<String, Value>) -> Vec<Value> {
    let mut numbered: Vec<(usize, Value)> = params
        .into_iter()
        .filter_map(|(k, v)| k.trim_start_matches('$').parse().ok().map(|i| (i, v)))
        .collect();
    numbered.sort_by_key(|(i, _)| *i);
    numbered.into_iter().map(|(_, v)| v).collect()
}

fn starts_with_keyword(text: &str, keyword: &str) -> bool {
    // `get`, not an index: a multi-byte character may sit across that offset.
    text.get(..keyword.len()).is_some_and(|head| head.eq_ignore_ascii_case(keyword)) && text[keyword.len()..].starts_with(char::is_whitespace)
}

fn plan_result(plan: &str) -> QueryResult {
    let rows: Vec<Vec<Json>> = plan.lines().map(|line| vec![Json::String(line.to_string())]).collect();
    QueryResult {
        columns: vec!["plan".into()],
        row_count: rows.len(),
        rows,
        truncated: false,
        elapsed_ms: 0,
        graph: None,
    }
}

/// The absolute, canonical form of a graph path, used everywhere a graph is
/// identified (settings, sources, locks). On Windows the `\\?\` prefix that
/// `canonicalize` adds is dropped; HawDB and users expect the plain form.
pub fn normalize_path(path: &Path) -> PathBuf {
    let path = path
        .canonicalize()
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(stripped) if !stripped.starts_with("UNC") => PathBuf::from(stripped),
        _ => path.to_path_buf(),
    }
}

/// Where HawDB can stop flushing parent folders when it opens the graph at the
/// canonical `path`: the home folder, for a graph inside it. Windows provides
/// that folder and keeps it in place, so we vouch for it being durable. Ordinary
/// users can't open `C:\Users` for writing, so without this no graph there opens.
/// Everything from the graph up to and including the home folder is still flushed.
/// This depends only on the path, as HawDB requires every open to agree.
fn durability_anchor(path: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let home = normalize_path(home?);
    (path != home && path.starts_with(&home)).then_some(home)
}

fn open_failure(path: &Path, err: HawDBError) -> OpenError {
    let message = err.to_string();
    let lower = message.to_ascii_lowercase();
    if lower.contains("lease") || lower.contains("already open") || lower.contains("owner.hawdb.lock") {
        return OpenError::Locked(lock::read_owner(path));
    }
    let hint = if cfg!(windows)
        && (lower.contains("os error 5") || lower.contains("access is denied") || lower.contains("permission denied"))
    {
        Some(
            "Outside your user folder, HawDB needs write access to every parent folder up to the drive root \
             to open a graph for writing. Keep the graph in your user folder or on a drive whose root you can \
             write to (e.g. D:\\graphs), or open it read-only."
                .to_string(),
        )
    } else {
        None
    };
    OpenError::Engine { message, hint }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_read_from_cypher_and_sql_errors() {
        assert_eq!(
            error_position("parse error: unexpected trailing input at byte 30 line 1 column 31 near `x`"),
            (Some(1), Some(31))
        );
        assert_eq!(
            error_position("sql parser error: Expected: an SQL statement, found: SELEC at Line: 2, Column: 5"),
            (Some(2), Some(5))
        );
        assert_eq!(error_position("semantic error: unknown variable"), (None, None));
    }

    #[test]
    fn a_byte_span_becomes_a_line_and_column_in_the_written_text() {
        let error = |message: &str| QueryError::new("parse", message);
        let written = "  SELECT name\nFROM t WHERE (";
        let ran = written.trim();
        let located = error("parse error: SQL syntax error UnexpectedToken at bytes 25..26").located_in(written, ran);
        assert_eq!((located.line, located.column), (Some(2), Some(14)));
        let located = error("parse error: SQL syntax error UnexpectedToken at bytes 0..5").located_in("SELEC 1", "SELEC 1");
        assert_eq!((located.line, located.column), (Some(1), Some(1)));
        // A message that already says where is left alone, and so is one that says nothing.
        let placed = QueryError { line: Some(3), column: Some(4), ..error("parse error at bytes 0..1") };
        let located = placed.located_in("x", "x");
        assert_eq!((located.line, located.column), (Some(3), Some(4)));
        assert_eq!(error("semantic error").located_in("x", "x").line, None);
    }

    #[test]
    fn explain_keyword_needs_a_word_boundary() {
        assert!(starts_with_keyword("explain MATCH (n) RETURN n", "EXPLAIN"));
        assert!(!starts_with_keyword("EXPLAINED", "EXPLAIN"));
        assert!(!starts_with_keyword("EXPLAIN", "EXPLAIN"));
        // The seventh byte is inside a character.
        assert!(!starts_with_keyword("WITH '中文' AS x RETURN x", "EXPLAIN"));
    }

    #[test]
    fn only_a_graph_inside_the_home_folder_gets_an_anchor() {
        let base = std::env::var_os("KHONSU_TEST_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        fs::create_dir_all(&base).unwrap();
        let dir = tempfile::tempdir_in(base).unwrap();
        let home = dir.path().join("home");
        let elsewhere = dir.path().join("elsewhere").join("graph");
        let inside = home.join("Documents").join("graph");
        // Only the folder name is shared, which doesn't make it inside.
        let sibling = dir.path().join("home2").join("graph");
        for path in [&inside, &elsewhere, &sibling] {
            fs::create_dir_all(path).unwrap();
        }
        let canonical_home = normalize_path(&home);

        assert_eq!(durability_anchor(&normalize_path(&inside), Some(&home)), Some(canonical_home.clone()));
        assert_eq!(durability_anchor(&normalize_path(&elsewhere), Some(&home)), None);
        assert_eq!(durability_anchor(&normalize_path(&sibling), Some(&home)), None);
        // HawDB wants an ancestor, so a graph can't anchor at itself.
        assert_eq!(durability_anchor(&canonical_home, Some(&home)), None);
        assert_eq!(durability_anchor(&normalize_path(&inside), None), None);
    }

    /// The temp folder is under the home folder on a normal Windows machine, and
    /// on drive C, where a graph couldn't be created before the anchor.
    #[cfg(windows)]
    #[test]
    fn a_graph_in_the_home_folder_can_be_created_and_reopened() {
        let temp = normalize_path(&std::env::temp_dir());
        if !dirs::home_dir().is_some_and(|home| temp.starts_with(normalize_path(&home))) {
            return;
        }
        let dir = tempfile::tempdir_in(&temp).unwrap();
        let path = dir.path().join("new").join("graph");
        let params = Map::new();

        let mut graph = Graph::create(&path, "test").unwrap();
        graph.run(Language::Cypher, "CREATE (:Person {name: 'Ada'})", &params, QueryOptions::default()).unwrap();
        drop(graph);

        let mut graph = Graph::open(&path, AccessMode::ReadWrite, "test").unwrap();
        let found = graph.run(Language::Cypher, "MATCH (p:Person) RETURN p.name", &params, QueryOptions::default()).unwrap();
        assert_eq!(found.rows.len(), 1);
        drop(graph);

        let mut graph = Graph::open(&path, AccessMode::ReadOnly, "test").unwrap();
        let found = graph.run(Language::Cypher, "MATCH (p:Person) RETURN p.name", &params, QueryOptions::default()).unwrap();
        assert_eq!(found.rows.len(), 1);
    }

    #[test]
    fn a_property_set_to_null_is_not_one_the_record_has() {
        let node = Value::Map(BTreeMap::from([
            ("_id".to_string(), Value::Int(1)),
            ("labels".to_string(), Value::List(vec![Value::String("Host".into())])),
            ("name".to_string(), Value::String("web".into())),
            ("region".to_string(), Value::Null),
        ]));
        assert_eq!(value_to_json(&node), serde_json::json!({"_id": 1, "labels": ["Host"], "name": "web"}));
        // A map someone returned keeps what they put in it.
        let map = Value::Map(BTreeMap::from([("region".to_string(), Value::Null)]));
        assert_eq!(value_to_json(&map), serde_json::json!({"region": null}));
    }

    #[test]
    fn values_round_trip_through_json() {
        let value = Value::Map(BTreeMap::from([
            ("n".to_string(), Value::Int(3)),
            ("f".to_string(), Value::Float(1.5)),
            ("l".to_string(), Value::List(vec![Value::Bool(true), Value::Null])),
        ]));
        assert_eq!(json_to_value(&value_to_json(&value)), value);
        assert_eq!(value_to_json(&Value::Binary(vec![0xab, 1])), serde_json::json!("\\xab01"));
    }

    #[test]
    fn prop_value_debug_matches_hawdb_value_debug() {
        let sample = serde_json::json!({
            "b": true,
            "f": 1.5,
            "i": 42,
            "l": ["a", 2, null],
            "n": null,
            "s": "web",
        });
        let prop_map: BTreeMap<String, PropValue> = sample
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), PropValue::from_json(v)))
            .collect();
        let hawdb_map: BTreeMap<String, Value> = prop_map
            .iter()
            .map(|(k, v)| (k.clone(), v.to_hawdb()))
            .collect();
        assert_eq!(format!("{prop_map:?}"), format!("{hawdb_map:?}"));
    }

    #[test]
    fn decimals_are_numbers_unless_a_double_would_lose_digits() {
        let decimal = |text: &str| match text.parse() {
            Ok(decimal) => Value::Decimal(decimal),
            Err(_) => panic!("not a decimal: {text}"),
        };
        assert_eq!(value_to_json(&decimal("19.99")), serde_json::json!(19.99));
        assert_eq!(value_to_json(&decimal("25.00")), serde_json::json!(25.0));
        assert_eq!(value_to_json(&decimal("-0.3")), serde_json::json!(-0.3));
        assert_eq!(value_to_json(&decimal("9007199254740993.0100")), serde_json::json!("9007199254740993.0100"));
        assert_eq!(value_to_json(&decimal("0.12345678901234567890")), serde_json::json!("0.12345678901234567890"));
    }

    #[test]
    fn temporal_values_are_iso_8601_strings() {
        use hawdb::temporal::{
            parse_date, parse_datetime, parse_local_datetime, parse_local_time, Duration, SignedDuration,
        };

        let date = parse_date("2026-10-30").unwrap();
        let time = parse_local_time("12:34:56").unwrap();
        let local = parse_local_datetime("2026-10-30T12:34:56").unwrap();
        let zoned = parse_datetime("2026-10-30T12:34:56+01:00").unwrap();
        assert_eq!(value_to_json(&Value::Date(date)), serde_json::json!("2026-10-30"));
        assert_eq!(value_to_json(&Value::LocalTime(time)), serde_json::json!("12:34:56"));
        assert_eq!(value_to_json(&Value::LocalDateTime(local)), serde_json::json!("2026-10-30T12:34:56"));
        assert_eq!(value_to_json(&Value::DateTime(zoned)), serde_json::json!("2026-10-30T12:34:56+01:00"));
        let duration = Value::duration(Duration::new(14, 3, SignedDuration::hours(5)).unwrap());
        assert_eq!(value_to_json(&duration), serde_json::json!("P1Y2M3DT5H"));
    }
}
