//! `.page` pages for KhonsuGraph: JSON that lays out blocks over the open HawDB
//! graph and an investigation report. The window draws them with its own
//! components; nothing in a page is run as code.
//!
//! ```text
//! src/syntax.rs    JSON that knows where each value was written
//! src/model.rs     what a page means, checked without a graph
//! src/filter.rs    filters: a click's pick, as `$name` predicates
//! src/report.rs    what a `findings` block shows of a report, and a page drafted from one
//! src/check.rs     `khonsu page check`: run every query read-only, check columns
//! src/comments.rs  review threads on blocks, kept beside the page
//! src/presence.rs  agent detection and legacy presence messages
//! src/remote.rs    the line between khonsu commands and the running window
//! src/zone.rs      the time zone a page shows its times in
//! ```

pub mod check;
pub mod comments;
pub mod filter;
pub mod model;
pub mod presence;
pub mod remote;
pub mod report;
pub mod syntax;
pub mod zone;

pub use model::{Block, Diagnostic, Filter, Layout, Query, Spec};
