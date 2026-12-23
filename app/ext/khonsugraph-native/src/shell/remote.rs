//! The window's side of the line to `khonsu` commands (see
//! `khonsu_page::remote`). Queries and checks run here, on the listener's
//! thread, against the window's own graph — HawDB leases a graph to one
//! process, so while the window has it this is the only way in. Presence,
//! open and state touch the views: each goes to the window as a
//! `shell.remote` event, `{id, message}`, and the listener waits for the
//! window to answer it (`shell.answer`). A sync runs here too, and tells the
//! window when it starts and ends (`sources.syncStarted`, `sources.syncEnded`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use khonsu_core::plugin::SyncReport;
use khonsu_page::remote::{self, Message, ServeGuard};
use serde_json::{json, Value};

use crate::events;

/// Where the answer to each message the window has yet to answer goes.
static PENDING: Mutex<Option<HashMap<u64, Sender<Value>>>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A sync or a write a command made, as the window shows it.
pub enum SyncNotice {
    /// `sources.syncStarted`: `{name}`.
    Started { name: String },
    /// `sources.syncEnded`: `{ok: true, report}` or `{ok: false, error}`.
    Ended(Box<Result<SyncReport, String>>),
    /// `khonsu query --write` changed the graph; the word is its keyword.
    /// `sources.wrote`: `{keyword}`.
    Wrote(String),
}

fn notice(notice: SyncNotice) {
    match notice {
        SyncNotice::Started { name } => events::push("sources.syncStarted", json!({ "name": name })),
        SyncNotice::Ended(result) => events::push(
            "sources.syncEnded",
            match *result {
                Ok(report) => json!({"ok": true, "report": report}),
                Err(error) => json!({"ok": false, "error": error}),
            },
        ),
        SyncNotice::Wrote(word) => events::push("sources.wrote", json!({ "keyword": word })),
    }
}

/// How long a command waits for the window before giving up.
const UI_ANSWER: Duration = Duration::from_secs(10);

const READ_ONLY: &str = "the window opened this graph read-only; reopen it for writing there to write with --write";

fn query_error(e: khonsu_core::QueryError) -> Value {
    json!({"error": {"kind": e.kind, "message": e.message, "detail": {"line": e.line, "column": e.column}}})
}

fn error(kind: &str, message: impl Into<String>) -> Value {
    json!({"error": {"kind": kind, "message": message.into()}})
}

/// Whether `graph` names the graph the window has open.
fn is_open_graph(graph: &str) -> Result<(), Value> {
    let open = crate::db::with_graph(|g| Ok(g.path().to_path_buf()))
        .map_err(|_| error("no_graph", "the window has no graph open"))?;
    if khonsu_core::normalize_path(Path::new(graph)) == open {
        Ok(())
    } else {
        Err(error(
            "other_graph",
            format!("the window has {} open, not {graph}", open.display()),
        ))
    }
}

pub(crate) fn handle(message: Message) -> Value {
    match message {
        Message::Query(request) => {
            if let Err(e) = is_open_graph(&request.graph) {
                return e;
            }
            // Without --write it only reads, and it is the engine that
            // refuses a write; with it, the window's graph must be writable.
            let options = khonsu_core::QueryOptions { max_rows: request.max_rows };
            let outcome = if request.write {
                crate::db::with_graph(|g| {
                    if g.mode() == khonsu_core::AccessMode::ReadOnly {
                        return Err(khonsu_core::QueryError { kind: "read_only".into(), message: READ_ONLY.into(), line: None, column: None });
                    }
                    g.run(request.language, &request.text, &request.params, options)
                })
            } else {
                crate::db::with_graph(|g| g.run_read(request.language, &request.text, &request.params, options))
            };
            match outcome {
                Ok(result) => {
                    if let Some(word) = request.write.then(|| khonsu_page::model::writing_keyword(request.language, &request.text)).flatten() {
                        notice(SyncNotice::Wrote(word));
                    }
                    serde_json::to_value(result).unwrap_or(Value::Null)
                }
                Err(e) if e.kind == "read_only" && !request.write => error("read_only", format!("{}; pass --write", e.message)),
                Err(e) => query_error(e),
            }
        }
        Message::Schema(request) => {
            if let Err(e) = is_open_graph(&request.graph) {
                return e;
            }
            match crate::db::schema() {
                Ok(schema) => serde_json::to_value(schema).unwrap_or(Value::Null),
                Err(e) => query_error(e),
            }
        }
        Message::Explain(request) => {
            if let Err(e) = is_open_graph(&request.graph) {
                return e;
            }
            match crate::db::explain(request.language, &request.text) {
                Ok(plan) => json!({ "plan": plan }),
                Err(e) => query_error(e),
            }
        }
        Message::Check(request) => {
            if let Err(e) = is_open_graph(&request.graph) {
                return e;
            }
            let path = Path::new(&request.path);
            let outcome = crate::db::with_graph(|g| {
                Ok(khonsu_page::check::check_file(path, g, request.summary))
            });
            match outcome {
                Ok(Ok(report)) => report,
                Ok(Err(e)) => json!({"error": {"kind": e.kind, "message": e.message, "code": e.exit_code()}}),
                Err(e) => error(&e.kind, e.message),
            }
        }
        Message::Sync(request) => {
            if let Err(e) = is_open_graph(&request.graph) {
                return e;
            }
            let Some(source) = khonsu_core::settings::load_sources().into_iter().find(|s| s.id == request.source) else {
                return error("not_found", format!("no source {:?}; see `khonsu source list`", request.source));
            };
            notice(SyncNotice::Started { name: source.name.clone() });
            // Its progress reaches the window from the sync itself (`sources.progress`).
            let result = crate::sources::run_remote_sync(&source, request.incremental, request.append);
            let answer = match &result {
                Ok(report) => serde_json::to_value(report).unwrap_or(Value::Null),
                Err(message) => error("sync", message.clone()),
            };
            notice(SyncNotice::Ended(Box::new(result)));
            answer
        }
        // The views answer these; the listener waits for them.
        other => {
            // A page shows who is working on it: its tab hears of each change.
            if let Message::Presence(update) = &other {
                events::push("page.presence", serde_json::to_value(update).unwrap_or(Value::Null));
            }
            let (tx, rx) = channel();
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            PENDING.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new).insert(id, tx);
            events::push("shell.remote", json!({"id": id, "message": other}));
            let reply = rx.recv_timeout(UI_ANSWER).unwrap_or_else(|_| error("busy", "the window did not answer in time"));
            if let Some(pending) = PENDING.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
                pending.remove(&id);
            }
            reply
        }
    }
}

/// The window's answer to the `shell.remote` event `id`. `false` when the
/// command had stopped waiting for it.
pub fn answer(id: u64, reply: Value) -> bool {
    let waiting = PENDING.lock().unwrap_or_else(PoisonError::into_inner).as_mut().and_then(|pending| pending.remove(&id));
    waiting.is_some_and(|tx| tx.send(reply).is_ok())
}

/// The registration commands find this window by; dropping it removes it.
static GUARD: Mutex<Option<ServeGuard>> = Mutex::new(None);

/// Start listening. The window listens until it quits (`stop`).
pub fn serve() {
    match remote::serve(handle) {
        Ok(guard) => *GUARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(guard),
        Err(e) => super::crash::log(format_args!("khonsu commands cannot reach this window: {e}")),
    }
}

/// Stop listening: the window is quitting.
pub fn stop() {
    GUARD.lock().unwrap_or_else(PoisonError::into_inner).take();
}
