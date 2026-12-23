//! Data sources (`sources.*`): the plugins a source can run on and the permissions they declare, a source's
//! configuration as its plugin describes it, testing, previewing and saving it, syncing configured sources
//! with progress and cancel, and rebuilding a graph an older HawDB wrote from its sources.
//!
//! The window chooses the words: what goes wrong here is sent as a `kind` (`read_only`, `cancelled`,
//! `field_required`, …) beside an English message, and progress as the plugin's own event.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use khonsu_core::plugin::{self, ApprovalState, PluginError, PluginInfo, SyncEvent, SyncReport};
use khonsu_core::protocol::{ConfigField, FieldKind, Request, SyncMode, PROTOCOL_VERSION};
use khonsu_core::settings::{self, Source};
use khonsu_core::{secrets, AccessMode, QueryError};
use serde_json::{json, Map, Value as Json};

use crate::{arg, db, error_json, error_of, events, json as to_json, unknown, Reply};

/// Normalize any JSON secret value to the exact string stored in the OS
/// keychain, so `test`, `preview`, and `sync` always send identical payloads.
fn secret_to_string(value: &Json) -> String {
    value
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| value.to_string())
}

/// Heuristic for `FieldKind::File` fields that expect a folder path (such as
/// `folders` plugin's `root` or AWS `fixture_dir`).
fn looks_like_directory_field(field: &ConfigField) -> bool {
    let key = field.key.to_ascii_lowercase();
    let label = field.label.to_ascii_lowercase();
    let help = field.help.to_ascii_lowercase();
    let has_word = |hay: &str| {
        hay.contains("folder")
            || hay.contains("directory")
            || hay.contains("dir")
            || hay.contains("文件夹")
            || hay.contains("目录")
    };
    key == "root" || has_word(&key) || has_word(&label) || has_word(&help)
}

/// Set to stop the running sync or preview; the plugin process is killed.
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// When the last `sources.progress` went to the window. A plugin may report every record; the window shows
/// only its latest line, so the rest are dropped rather than queued.
static LAST_PROGRESS: Mutex<Option<Instant>> = Mutex::new(None);
const PROGRESS_EVERY: Duration = Duration::from_millis(120);

/// Tells the window what a running sync or preview of `source` (its ID, or `""` for a source not saved yet)
/// just said: `sources.progress` with `{source, event}`, the event as `SyncEvent` serializes.
fn progress(source: &str, event: &SyncEvent) {
    let mut last = LAST_PROGRESS.lock().unwrap_or_else(PoisonError::into_inner);
    if last.is_some_and(|at| at.elapsed() < PROGRESS_EVERY) {
        return;
    }
    *last = Some(Instant::now());
    events::push("sources.progress", json!({"source": source, "event": event}));
}

fn begin_task() {
    CANCEL.store(false, Ordering::Relaxed);
    *LAST_PROGRESS.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn approval_word(state: ApprovalState) -> &'static str {
    match state {
        ApprovalState::Approved => "approved",
        ApprovalState::NotApproved => "not_approved",
        ApprovalState::Changed => "changed",
    }
}

/// A plugin as the window lists it: its manifest's fields, where it is, and whether it may run.
pub(crate) fn plugin_json(info: &PluginInfo) -> Json {
    json!({
        "id": info.id(),
        "name": info.manifest.name,
        "version": info.manifest.version,
        "description": info.manifest.description,
        "permissions": info.manifest.permissions,
        "dir": info.dir,
        "builtin": info.builtin,
        "approval": approval_word(plugin::approval_state(info)),
    })
}

fn approved(info: &PluginInfo) -> bool {
    plugin::approval_state(info) == ApprovalState::Approved
}

fn find(id: &str) -> Result<PluginInfo, String> {
    plugin::find(id).map_err(|e| error_of("not_found", e))
}

/// What a source form holds: config, then secrets.
type FormValues = (Map<String, Json>, Map<String, Json>);

/// A form as the window sends it: the plugin's fields, what was typed in each (text, or a flag for a
/// `bool`), and the source being edited, if any.
struct Form {
    info: PluginInfo,
    fields: Vec<ConfigField>,
    typed: Map<String, Json>,
    existing: Option<Source>,
}

impl Form {
    fn read(args: &Json) -> Result<Self, String> {
        let existing = match arg::<Option<String>>(args, "existing")? {
            Some(id) => Some(
                settings::try_load_sources()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| error_of("not_found", format!("no source {id:?}")))?,
            ),
            None => None,
        };
        Ok(Self {
            info: find(&arg::<String>(args, "plugin")?)?,
            fields: arg(args, "fields")?,
            typed: arg::<Option<Map<String, Json>>>(args, "values")?.unwrap_or_default(),
            existing,
        })
    }

    fn has_stored_secret(&self, key: &str) -> bool {
        self.existing.as_ref().is_some_and(|s| s.secret_keys.iter().any(|k| k == key))
    }

    /// Config and secrets as typed in, checked against the plugin's fields. What fails is
    /// `{kind: field_required | field_number | field_json, label, message}`.
    fn values(&self) -> Result<FormValues, String> {
        let field_error = |kind: &str, field: &ConfigField, message: String| json!({"kind": kind, "label": field.label, "message": message}).to_string();
        let mut config = Map::new();
        let mut secret_values = Map::new();
        for field in &self.fields {
            let typed = self.typed.get(&field.key);
            let value = match field.kind {
                FieldKind::Bool => Json::Bool(typed.and_then(Json::as_bool).unwrap_or(false)),
                _ => {
                    let text = typed.and_then(Json::as_str).unwrap_or_default().trim().to_string();
                    if text.is_empty() {
                        if field.required && !(field.secret && self.has_stored_secret(&field.key)) {
                            return Err(field_error("field_required", field, format!("{} is required", field.label)));
                        }
                        continue;
                    }
                    match field.kind {
                        FieldKind::Json => serde_json::from_str(&text).map_err(|e| field_error("field_json", field, format!("{}: {e}", field.label)))?,
                        FieldKind::Number => text
                            .parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                            .map(Json::Number)
                            .ok_or_else(|| field_error("field_number", field, format!("{} must be a number", field.label)))?,
                        _ => Json::String(text),
                    }
                }
            };
            if field.secret {
                // Keychain storage always persists and reloads secrets as
                // strings; normalize here so test/preview match sync identically.
                secret_values.insert(field.key.clone(), Json::String(secret_to_string(&value)));
            } else {
                config.insert(field.key.clone(), value);
            }
        }
        Ok((config, secret_values))
    }

    /// What `test` and `preview` send the plugin: the form's values, with the secrets left empty read from
    /// the keychain for a source that has them stored.
    fn request(&self) -> Result<Request, String> {
        let (config, mut secret_values) = self.values()?;
        if let Some(source) = &self.existing {
            for key in &source.secret_keys {
                if !secret_values.contains_key(key) {
                    if let Ok(Some(value)) = secrets::get(&source.id, key) {
                        secret_values.insert(key.clone(), Json::String(value));
                    }
                }
            }
        }
        Ok(Request {
            protocol: PROTOCOL_VERSION,
            config,
            secrets: secret_values,
            mode: SyncMode::Full,
            cursor: None,
        })
    }

    /// Saves the source, secrets to the keychain, for the graph that is open. A secret written here is taken
    /// back when the source itself cannot be saved, so a failure leaves nothing behind.
    fn save(&self, name: &str, plugin_name: &str) -> Result<Source, String> {
        let (config, secret_values) = self.values()?;
        let graph = db::current().ok_or_else(|| error_of("no_graph", "No graph is open."))?;
        if graph.read_only {
            return Err(error_of("read_only", READ_ONLY));
        }
        // Validate that sources.json is readable before writing anything to
        // the OS keychain, so a corrupt config never leaves orphan secrets.
        settings::try_load_sources().map_err(|e| e.to_string())?;
        let name = match name.trim() {
            "" => plugin_name.to_string(),
            typed => typed.to_string(),
        };
        let existing = self.existing.as_ref();
        let id = existing.map(|s| s.id.clone()).unwrap_or_else(|| settings::new_source_id(&name));
        let existing_keys: Vec<String> = existing.map(|s| s.secret_keys.clone()).unwrap_or_default();
        let mut secret_keys = existing_keys.clone();
        let mut newly_written: Vec<String> = Vec::new();
        for (key, value) in &secret_values {
            let text = secret_to_string(value);
            if let Err(e) = secrets::set(&id, key, &text) {
                for written in &newly_written {
                    let _ = secrets::delete(&id, written);
                }
                return Err(error_of("keychain", e));
            }
            if !existing_keys.contains(key) {
                newly_written.push(key.clone());
            }
            if !secret_keys.contains(key) {
                secret_keys.push(key.clone());
            }
        }
        let source = Source {
            id: id.clone(),
            name,
            plugin: self.info.id().to_string(),
            graph: graph.path,
            config,
            secret_keys,
            cursor: existing.and_then(|s| s.cursor.clone()),
            patterns: existing.map(|s| s.patterns.clone()).unwrap_or_default(),
            last_sync: existing.and_then(|s| s.last_sync.clone()),
            runs: existing.map(|s| s.runs.clone()).unwrap_or_default(),
        };
        if let Err(e) = settings::upsert_source(source.clone()) {
            for written in &newly_written {
                let _ = secrets::delete(&id, written);
            }
            return Err(e.to_string());
        }
        Ok(source)
    }
}

const READ_ONLY: &str = "The graph is open read-only; it can't be synced";

/// Sync `source` into the open graph. Holds the graph for the whole sync:
/// HawDB has one writer. The error's kind is `read_only`, `cancelled`, `no_graph` or `plugin`.
fn run_sync(source: &Source, mode: SyncMode, append: bool) -> Result<SyncReport, QueryError> {
    let error = |kind: &str, message: String| QueryError { kind: kind.into(), message, line: None, column: None };
    db::with_graph(|graph| {
        if graph.mode() == AccessMode::ReadOnly {
            return Err(error("read_only", READ_ONLY.into()));
        }
        plugin::sync_source_with(graph, source, mode, append, &CANCEL, |event| progress(&source.id, &event)).map_err(|e| match e {
            PluginError::Cancelled => error("cancelled", "Cancelled".into()),
            other => error("plugin", other.to_string()),
        })
    })
}

/// A sync asked for by `khonsu plugin sync` while this window holds the graph.
/// Runs on the caller's thread; its progress reaches the window as `sources.progress`, the same as a sync
/// the window started, so whoever calls this only has to say when it starts and ends.
pub fn run_remote_sync(source: &Source, incremental: bool, append: bool) -> Result<SyncReport, String> {
    begin_task();
    let mode = if incremental { SyncMode::Incremental } else { SyncMode::Full };
    run_sync(source, mode, append).map_err(|e| e.message)
}

fn source_by_id(id: &str) -> Result<Source, String> {
    settings::load_sources()
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| error_of("not_found", format!("no source {id:?}")))
}

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // → [{…plugin, describe?, error?}]: every plugin a source can run on, built-in first. `describe` is
        // what an approved plugin says of itself, `error` why it could not say.
        "sources.plugins" => Ok(Json::Array(
            plugin::list()
                .iter()
                .map(|info| {
                    let mut entry = plugin_json(info);
                    // Describing a plugin runs it, so one waiting for
                    // approval is listed by its manifest alone.
                    if approved(info) {
                        match plugin::describe(info) {
                            Ok(describe) => entry["describe"] = json!(describe),
                            Err(e) => entry["error"] = json!(e.to_string()),
                        }
                    }
                    entry
                })
                .collect(),
        )),
        // {id} → plugin (`id, name, version, description, permissions, dir, builtin, approval`).
        "sources.plugin" => Ok(plugin_json(&find(&arg::<String>(args, "id")?)?)),
        // {id} → plugin, approved as it is now.
        "sources.approve" => {
            let info = find(&arg::<String>(args, "id")?)?;
            plugin::approve(&info).map_err(|e| e.to_string())?;
            Ok(plugin_json(&info))
        }
        // {id} → {describe, directoryFields}: what an approved plugin takes, which runs it; and the keys of
        // its file fields that look like they want a folder.
        "sources.describe" => {
            let info = find(&arg::<String>(args, "id")?)?;
            let describe = plugin::describe(&info).map_err(|e| e.to_string())?;
            let directories: Vec<&str> = describe
                .config
                .iter()
                .filter(|f| f.kind == FieldKind::File && looks_like_directory_field(f))
                .map(|f| f.key.as_str())
                .collect();
            Ok(json!({"describe": describe, "directoryFields": directories}))
        }
        // {path} → plugin: installs the folder holding `khonsu-plugin.json`, or the `.zip` of one, at `path`.
        "sources.install" => {
            let from: PathBuf = arg(args, "path")?;
            Ok(plugin_json(&plugin::install(&from).map_err(|e| e.to_string())?))
        }
        // {plugin, fields, values, existing?} → {ok, message}: asks the plugin whether it can reach its
        // source as the form is filled in.
        "sources.test" => {
            let form = Form::read(args)?;
            let request = form.request()?;
            let (ok, message) = plugin::test(&form.info, &request).map_err(|e| e.to_string())?;
            Ok(json!({"ok": ok, "message": message}))
        }
        // {plugin, fields, values, existing?} → {nodes, edges, labels, relationship_types, samples}: a sync
        // that writes nothing. Reports `sources.progress`; `sources.cancel` stops it (kind `cancelled`).
        "sources.preview" => {
            let form = Form::read(args)?;
            let request = form.request()?;
            begin_task();
            let preview = plugin::preview(&form.info, &request, &CANCEL, |event| progress("", &event)).map_err(|e| match e {
                PluginError::Cancelled => error_of("cancelled", "Cancelled"),
                other => other.to_string(),
            })?;
            let samples: Vec<String> = preview
                .sample_nodes
                .iter()
                .map(|n| serde_json::to_string(n).unwrap_or_default())
                .chain(preview.sample_edges.iter().map(|e| serde_json::to_string(e).unwrap_or_default()))
                .collect();
            Ok(json!({
                "nodes": preview.nodes,
                "edges": preview.edges,
                "labels": preview.labels,
                "relationship_types": preview.relationship_types,
                "samples": samples,
            }))
        }
        // {plugin, fields, values, existing?, name, pluginName} → Source: saves the source for the open
        // graph, its secrets to the keychain. An empty `name` is the plugin's.
        "sources.save" => {
            let form = Form::read(args)?;
            let name: String = arg::<Option<String>>(args, "name")?.unwrap_or_default();
            let plugin_name: String = arg::<Option<String>>(args, "pluginName")?.unwrap_or_else(|| form.info.manifest.name.clone());
            to_json(&form.save(&name, &plugin_name)?)
        }
        // {id, mode: "incremental" | "full", append?} → SyncReport: syncs the source into the open graph,
        // which it holds until done. Reports `sources.progress`; `sources.cancel` stops it.
        "sources.sync" => {
            let source = source_by_id(&arg::<String>(args, "id")?)?;
            let mode = match arg::<Option<String>>(args, "mode")?.as_deref() {
                Some("incremental") => SyncMode::Incremental,
                _ => SyncMode::Full,
            };
            begin_task();
            to_json(&run_sync(&source, mode, arg::<Option<bool>>(args, "append")?.unwrap_or(false)).map_err(error_json)?)
        }
        // Stops the running sync or preview. Quick: may be called with `callSync`.
        "sources.cancel" => {
            cancel();
            Ok(Json::Null)
        }
        // {id}: removes a source and its keychain entries. Nodes it wrote stay in the graph.
        "sources.remove" => {
            let source = source_by_id(&arg::<String>(args, "id")?)?;
            for key in &source.secret_keys {
                let _ = secrets::delete(&source.id, key);
            }
            settings::remove_source(&source.id).map_err(|e| e.to_string())?;
            Ok(Json::Null)
        }
        // {path} → {sources: [name], missing: [plugin id]}: what the graph at `path` could be rebuilt from,
        // and the plugins that would need but are not installed.
        "sources.rebuildInfo" => {
            let path: PathBuf = arg(args, "path")?;
            let sources = khonsu_core::rebuild::sources_of(&path);
            let missing = khonsu_core::rebuild::missing_plugins(&sources);
            let names: Vec<&str> = sources.iter().map(|s| s.name.as_str()).collect();
            Ok(json!({"sources": names, "missing": missing}))
        }
        // {path} → {nodes, edges, backup, failed: [{source, error}]}: makes the graph an older HawDB wrote
        // again from its data sources (see `khonsu_core::rebuild`), the old files kept beside it.
        "sources.rebuild" => {
            let path: PathBuf = arg(args, "path")?;
            let cancel = AtomicBool::new(false);
            let report = khonsu_core::rebuild::rebuild(&path, db::PROGRAM, &cancel, |_, _| {}).map_err(|e| e.to_string())?;
            let nodes: u64 = report.synced.iter().map(|r| r.merge.nodes_written).sum();
            let edges: u64 = report.synced.iter().map(|r| r.merge.edges_written).sum();
            Ok(json!({"nodes": nodes, "edges": edges, "backup": report.backup, "failed": report.failed}))
        }
        // Forgets the open graph's query history, and no other graph's. It is here with the sidebar's other
        // lists because `graph.clearHistory` empties the whole file.
        "sources.clearHistory" => {
            let graph = db::current().ok_or_else(|| error_of("no_graph", "No graph is open."))?.path;
            let path = settings::config_dir().join("history.json");
            khonsu_core::store::update(&path, |history: &mut Vec<settings::HistoryEntry>| {
                history.retain(|h| h.graph != graph);
                Ok::<(), std::io::Error>(())
            })
            .map_err(|e| e.to_string())?;
            Ok(Json::Null)
        }
        _ => unknown(method),
    }
}

#[cfg(test)]
mod tests {
    use super::{looks_like_directory_field, secret_to_string};
    use khonsu_core::protocol::{ConfigField, FieldKind};
    use serde_json::json;

    #[test]
    fn secret_serialization_matches_keychain_string_form() {
        assert_eq!(secret_to_string(&json!("tok")), "tok");
        assert_eq!(secret_to_string(&json!(12345)), "12345");
        assert_eq!(secret_to_string(&json!({"k": "v"})), r#"{"k":"v"}"#);
    }

    #[test]
    fn directory_field_heuristic_distinguishes_folders_and_files() {
        let field = |key: &str, label: &str, help: &str| ConfigField {
            key: key.into(),
            label: label.into(),
            kind: FieldKind::File,
            required: true,
            secret: false,
            default: None,
            help: help.into(),
        };
        assert!(looks_like_directory_field(&field("root", "Folder", "The folder to read")));
        assert!(looks_like_directory_field(&field("fixture_dir", "Fixture", "")));
        assert!(!looks_like_directory_field(&field("node_file", "Node file", "CSV with one node per row")));
    }
}
