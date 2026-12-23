//! KhonsuGraph's Rust for its TSX window (`khonsugraph-native`).
//!
//! The window calls one function, `Khonsu.call(method, args)`: a dotted method name and its arguments as
//! JSON, answered with JSON. Each area of the app answers the methods under its own prefix, in a file of
//! its own:
//!
//! | prefix | file | what |
//! |---|---|---|
//! | `graph.` `settings.` | `graph.rs` | the open graph, its schema and lists, stored preferences |
//! | `query.` | `query.rs` | running and explaining statements |
//! | `shell.` | `shell/` | the command line link, crash reports, updates, `khonsu` commands reaching the window |
//! | `sources.` | `sources.rs` | data sources and their syncs |
//! | `market.` | `market.rs` | the plugin marketplace |
//! | `canvas.` | `canvas.rs` | the graph canvas: neighbors, walks, investigations, plugin analyses |
//! | `page.` | `page.rs` | `.page` pages |
//! | `workspace.` | `workspace.rs` | the tabs' files: which `.page` a path names, where exports go |
//!
//! `call` runs on a blocking thread, so a method may hold the graph for as long as HawDB takes;
//! `callSync` runs inside the TSX call, for what is quick and never touches the graph. What Rust has to
//! say without being asked (a sync's progress, a `khonsu` command) is queued with [`events::push`] and
//! read by the window with `Khonsu.poll()`.

use nsh_core::prelude::*;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;

pub mod canvas;
pub mod page;
pub mod db;
pub mod events;
pub mod graph;
pub mod market;
pub mod query;
pub mod shell;
pub mod sources;
pub mod workspace;

#[native_module("khonsugraph-native")]
fn native(registry: &mut Registry) {
    registry.module::<Khonsu>();
}

/// What a method answers: JSON, or what went wrong. A query's error is JSON too (`error_json`), so the
/// window can show its line and column.
pub type Reply = Result<Json, String>;

/// The window's calls into Rust.
#[module]
pub struct Khonsu;

#[module]
impl Khonsu {
    /// Runs `method` off the UI thread: `args` and the answer are JSON.
    pub async fn call(method: String, args: String) -> Result<String, String> {
        blocking(move || dispatch(&method, &args)).await.map_err(|e| e.to_string())?
    }

    /// Runs `method` inside the call: only for methods that are quick and do not touch the graph.
    pub fn call_sync(method: String, args: String) -> Result<String, String> {
        dispatch(&method, &args)
    }

    /// What Rust queued for the window since the last call: a JSON array of `{name, payload}`.
    pub fn poll() -> String {
        events::drain()
    }

    /// Shows the system's open dialog and answers the path picked, `""` when the person cancelled. `kind`
    /// is `"file"`, `"folder"` or `"any"` (either, where the system's dialog can: macOS; a file
    /// elsewhere); `label` names the button that confirms (`""`: the system's).
    pub async fn pick_path(kind: String, label: String) -> Result<String, String> {
        use nsh_core::file_dialog::OpenDialog;
        let mut dialog = match kind.as_str() {
            "folder" => OpenDialog::folders(),
            "any" => OpenDialog::files_and_folders(),
            _ => OpenDialog::files(),
        };
        if !label.is_empty() {
            dialog = dialog.button_label(label);
        }
        let picked = pick_paths(dialog).await?;
        Ok(picked.and_then(|paths| paths.into_iter().next()).map(|path| path.display().to_string()).unwrap_or_default())
    }
}

fn dispatch(method: &str, args: &str) -> Result<String, String> {
    let args: Json = if args.is_empty() { Json::Null } else { serde_json::from_str(args).map_err(|e| format!("{method}: {e}"))? };
    let area = method.split('.').next().unwrap_or_default();
    let reply = match area {
        "graph" | "settings" => graph::call(method, &args),
        "query" => query::call(method, &args),
        "shell" => shell::call(method, &args),
        "sources" => sources::call(method, &args),
        "market" => market::call(method, &args),
        "canvas" => canvas::call(method, &args),
        "page" => page::call(method, &args),
        "workspace" => workspace::call(method, &args),
        _ => unknown(method),
    };
    reply.map(|mut value| {
        tag_large_integers(&mut value);
        value.to_string()
    })
}

/// The largest integer a JavaScript number holds exactly, along with every smaller one.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
/// What a string standing for a large integer starts with (`src/native.ts` reads it).
const LARGE_INTEGER: &str = "\u{0}int:";

/// Turns the integers `JSON.parse` would round into tagged strings, which the window reads as `BigInt`s.
/// It sends them back as plain JSON integers, so nothing here has to undo this.
pub(crate) fn tag_large_integers(value: &mut Json) {
    match value {
        Json::Number(n) => {
            let size = n.as_i64().map(i64::unsigned_abs).or_else(|| n.as_u64());
            if size.is_some_and(|size| size > MAX_SAFE_INTEGER) {
                *value = Json::String(format!("{LARGE_INTEGER}{n}"));
            }
        }
        Json::Array(items) => items.iter_mut().for_each(tag_large_integers),
        Json::Object(map) => map.values_mut().for_each(tag_large_integers),
        _ => {}
    }
}

/// The answer to a method no area has.
pub fn unknown(method: &str) -> Reply {
    Err(format!("unknown method {method}"))
}

/// The argument `key` of a call, as a `T`. A missing key is `null`, so an `Option` may be left out.
pub fn arg<T: DeserializeOwned>(args: &Json, key: &str) -> Result<T, String> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Json::Null)).map_err(|e| format!("argument `{key}`: {e}"))
}

/// A value as the JSON a method answers.
pub fn json<T: serde::Serialize>(value: &T) -> Reply {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// A query's error as the JSON text the window's `NativeError` reads: `{kind, message, line, column}`.
pub fn error_json(error: khonsu_core::QueryError) -> String {
    serde_json::json!({"kind": error.kind, "message": error.message, "line": error.line, "column": error.column}).to_string()
}

/// An error of some `kind` with a message, in the same shape.
pub fn error_of(kind: &str, message: impl std::fmt::Display) -> String {
    serde_json::json!({"kind": kind, "message": message.to_string()}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_integers_a_double_would_round_are_tagged() {
        let mut value = json!({"id": 9007199254740991_i64, "big": [1234567890123456789_i64, -9007199254740992_i64], "max": u64::MAX, "f": 1e300, "s": "1234567890123456789"});
        tag_large_integers(&mut value);
        assert_eq!(
            value,
            json!({"id": 9007199254740991_i64, "big": ["\u{0}int:1234567890123456789", "\u{0}int:-9007199254740992"], "max": "\u{0}int:18446744073709551615", "f": 1e300, "s": "1234567890123456789"})
        );
    }
}
