//! The view half of `.dash` dashboards: a spec as a workspace tab.
//! Parsing, validation, filters and comments live in `khonsu-dash`; this
//! module renders graph, table, card and text panels.

pub use khonsu_dash::{comments, filter, model};

pub mod comment_card;
pub mod complete;
pub mod highlight;
pub mod prepare;
pub mod tabs;
pub mod view;
pub mod watch;
mod wheel;
