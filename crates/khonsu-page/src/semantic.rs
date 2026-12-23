//! A page's queries in the ontology's words.
//!
//! ```json
//! "ontology": "ontology",
//! "queries": { "hosts": { "cypher": "MATCH (p:Process)-[r:runs_on]->(d:Device) RETURN p, r, d", "semantic": true } }
//! ```
//!
//! A query marked `semantic` names concepts and relationships where it would
//! name labels and types, as `khonsu query --semantic` does: before it runs it
//! is rewritten into the labels and types of the graph it runs on, and checked
//! against them (`khonsu_core::semantic::prepare`). So one page reads graphs
//! whose sources call a device `Host`, `Server` or `WazuhAgent`.
//!
//! The library is the one every command reads (the core ontology, the config
//! folder's and each plugin's `ontology` folder), then the files or folders the
//! page names in `ontology`, beside the page like its report.

use std::path::{Path, PathBuf};

use khonsu_core::ontology::Library;
use khonsu_core::schema::GraphSchema;
use khonsu_core::semantic::{self, Prepared, Refused};

use crate::model::{Query, Spec};

/// Whether any query of the page is in the ontology's words.
pub fn used(spec: &Spec) -> bool {
    spec.queries.iter().any(|query| query.semantic)
}

/// The library a page's semantic queries read, or which of the paths it
/// names cannot be used.
pub fn library(page: &Path, spec: &Spec) -> Result<Library, String> {
    let mut extra: Vec<PathBuf> = Vec::new();
    for written in &spec.ontology {
        let path = crate::report::beside(page, "ontology", written)?;
        if !path.exists() {
            return Err(format!("ontology {written:?}: there is no {}", path.display()));
        }
        extra.push(path);
    }
    Ok(Library::load(&extra))
}

/// The statement `query` runs on the graph `schema` describes: its own text,
/// or for a semantic query the text rewritten and checked.
pub fn statement(library: &Library, schema: &GraphSchema, query: &Query) -> Result<Option<Prepared>, Refused> {
    if !query.semantic {
        return Ok(None);
    }
    semantic::prepare(library, schema, &query.text).map(Some)
}
