//! `.page` pages for KhonsuGraph: JSON that lays out blocks over the open HawDB
//! graph and an investigation report. The window draws them with its own
//! components; nothing in a page is run as code.
//!
//! ```text
//! src/syntax.rs    JSON that knows where each value was written
//! src/model.rs     what a page means, checked without a graph
//! src/semantic.rs  queries in the ontology's words, rewritten for the graph they run on
//! src/report.rs    what a `findings` block shows of a report, and a page drafted from one
//! src/check.rs     `khonsu page check`: run every query read-only, check columns
//! src/comments.rs  review threads on blocks, kept beside the page
//! src/presence.rs  agent detection
//! src/remote.rs    the line between khonsu commands and the running window
//! ```

pub mod check;
pub mod comments;
pub mod model;
pub mod presence;
pub mod remote;
pub mod report;
pub mod semantic;
pub mod syntax;

pub use model::{Block, Diagnostic, Layout, Query, Spec};
