//! The open graph, its schema and lists, and stored preferences.

use std::path::PathBuf;

use khonsu_core::settings::{self, Settings};
use khonsu_core::OpenError;
use serde_json::{json, Value as Json};

use crate::{arg, db, error_json, json as to_json, unknown, Reply};

fn info(info: &db::GraphInfo) -> Json {
    json!({"path": info.path, "name": info.name(), "readOnly": info.read_only})
}

/// How an open failed, for the window to say in its own words: `{kind, message, path?, hint?}`.
fn open_error(error: OpenError) -> String {
    let message = error.to_string();
    let (kind, path, hint) = match &error {
        OpenError::Locked(_) => ("locked", None, None),
        OpenError::NotAGraph(path) => ("not_a_graph", Some(path.clone()), None),
        OpenError::NotEmpty(path) => ("not_empty", Some(path.clone()), None),
        OpenError::OldFormat(path) => ("old_format", Some(path.clone()), None),
        OpenError::Engine { message: _, hint } => ("engine", None, hint.clone()),
        _ => ("failed", None, None),
    };
    let engine = match &error {
        OpenError::Engine { message, .. } => Some(message.clone()),
        _ => None,
    };
    json!({"kind": kind, "message": message, "path": path, "hint": hint, "engine": engine, "current": db::current().as_ref().map(info)}).to_string()
}

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // {path, create?, readOnly?} → GraphInfo. On failure the error's `current` is the graph still open.
        "graph.open" => {
            let path: PathBuf = arg(args, "path")?;
            let opened = if arg::<Option<bool>>(args, "create")?.unwrap_or(false) {
                db::create(&path)
            } else {
                db::open(&path, arg::<Option<bool>>(args, "readOnly")?.unwrap_or(false))
            };
            let opened = opened.map_err(open_error)?;
            remember(Some(&opened));
            Ok(info(&opened))
        }
        "graph.close" => {
            db::close();
            remember(None);
            Ok(Json::Null)
        }
        "graph.current" => Ok(db::current().as_ref().map(info).unwrap_or(Json::Null)),
        "graph.schema" => to_json(&db::schema().map_err(error_json)?),
        // {} → what the open graph's labels and relationship types mean, by the ontology library
        // (`khonsu_core::ontology::Overview`): {labels: {label: [concept]}, types: {type: [relationship]},
        // concepts: [{name, description, holds, draft}], relationships: the same, problems}.
        "graph.ontology" => {
            let schema = db::schema().map_err(error_json)?;
            to_json(&khonsu_core::ontology::overview(&khonsu_core::ontology::Library::load(&[]), &schema))
        }
        // The open graph's sources and history, and the recent graphs.
        "graph.lists" => {
            let current = db::current().map(|g| g.path);
            let sources: Vec<_> = settings::load_sources().into_iter().filter(|s| current.as_ref() == Some(&s.graph)).collect();
            let history: Vec<_> = settings::load_history().into_iter().filter(|h| current.as_ref() == Some(&h.graph)).collect();
            Ok(json!({"sources": sources, "history": history, "recent": Settings::load().recent}))
        }
        "graph.forgetRecent" => {
            let path: PathBuf = arg(args, "path")?;
            let stored = Settings::update(|stored| {
                stored.recent.retain(|p| *p != path);
                if stored.last_opened.as_deref() == Some(path.as_path()) {
                    stored.last_opened = None;
                }
            })
            .map_err(|e| e.to_string())?;
            to_json(&stored.recent)
        }
        "graph.clearHistory" => settings::clear_history().map(|_| Json::Null).map_err(|e| e.to_string()),
        "graph.isGraphDir" => Ok(json!(khonsu_core::engine::is_graph_dir(&arg::<PathBuf>(args, "path")?))),
        // What the window starts from: the graph to reopen, the recent ones, theme and language.
        "settings.load" => {
            let stored = Settings::load();
            Ok(json!({
                "lastOpened": stored.last_opened.filter(|p| p.exists()),
                "recent": stored.recent,
                "values": stored.values,
                "configDir": settings::config_dir(),
            }))
        }
        "settings.get" => Ok(json!(Settings::get_value(&arg::<String>(args, "key")?))),
        "settings.set" => Settings::set_value(&arg::<String>(args, "key")?, &arg::<String>(args, "value")?)
            .map(|_| Json::Null)
            .map_err(|e| e.to_string()),
        _ => unknown(method),
    }
}

/// Remembers the graph as the one to reopen next launch (or, with `None`, that there is none).
fn remember(graph: Option<&db::GraphInfo>) {
    let stored = Settings::update(|stored| match graph {
        Some(info) => stored.note_opened(&info.path),
        None => stored.last_opened = None,
    });
    if let Err(error) = stored {
        eprintln!("the open graph was not remembered: {error}");
    }
}
