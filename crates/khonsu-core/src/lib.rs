//! Shared core of KhonsuGraph: HawDB access, results, schema, the data-source
//! plugin host and per-user settings. The desktop app and the `khonsu` CLI are
//! thin layers over this crate.

pub mod analysis;
pub mod audit;
mod compression;
mod cypher_columns;
pub mod engine;
pub mod evidence;
pub mod explore;
pub mod investigation;
pub mod link;
pub mod location;
pub mod lock;
pub mod marketplace;
pub mod merge;
pub mod ontology;
pub mod plugin;
pub mod plugin_analysis;
pub mod rebuild;
pub mod report;
pub mod result;
pub mod schema;
pub mod semantic;
pub mod secrets;
pub mod settings;
pub mod snapshot;
pub mod store;
pub mod template;
pub mod util;

pub use engine::{normalize_path, AccessMode, Graph, Language, OpenError, QueryError, QueryOptions};
pub use khonsu_plugin_protocol as protocol;
pub use result::{GraphData, GraphEdge, GraphNode, QueryResult};
pub use schema::GraphSchema;

/// The HawDB release this build links, for crash reports and About.
pub const HAWDB_VERSION: &str = env!("KHONSU_HAWDB_VERSION");
