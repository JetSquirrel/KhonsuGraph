//! What Rust tells the window without being asked: queued here, read by `Khonsu.poll()`.

use serde_json::{json, Value as Json};
use std::sync::{Mutex, PoisonError};

static QUEUE: Mutex<Vec<Json>> = Mutex::new(Vec::new());

/// Queues an event for the window (`onNative(name, …)` in `src/native.ts`).
pub fn push(name: &str, payload: Json) {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner).push(json!({"name": name, "payload": payload}));
}

/// The queued events as a JSON array, leaving the queue empty.
pub fn drain() -> String {
    let events = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(PoisonError::into_inner));
    if events.is_empty() {
        return "[]".into();
    }
    let mut events = Json::Array(events);
    crate::tag_large_integers(&mut events);
    events.to_string()
}
