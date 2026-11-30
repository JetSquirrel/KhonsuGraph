//! What the tree means: three block kinds, a fixed set of attributes, and
//! references that must resolve. Ported from DuckLocal's `.dash` format; the
//! queries read a HawDB graph instead of DuckDB.
//!
//! The rules a `.dash` file lives by:
//!
//! * a `query` block holds one statement: a `cypher` attribute or a `sql`
//!   attribute (PostgreSQL dialect), heredoc or string, and nothing that
//!   writes;
//! * a `plot` block holds `type`, `query`, `x` and `y`, plus an optional
//!   `series` and `title`; a `table` shows its query's every column and
//!   needs neither `x` nor `y`;
//! * a `graph` draws the nodes and relationships its query returns, on the
//!   same canvas as the query tab's Graph view, and takes no `x` or `y`; an
//!   optional `caption` names the node property shown under each node, and
//!   `group` a node property whose values gather nodes into outlined groups
//!   that collapse into one node (a community id, a country, an owner);
//!   `color` names a node property whose values color the nodes, `colors`
//!   fixes the color of some values (`["confirmed=good", "open=#d03b3b"]`),
//!   and `size` names a numeric node property that sizes them;
//! * a `pie` takes `x` (the slices) and `y` (their sizes), and no `series`;
//! * a `map` takes `lat` and `lng` instead of `x` and `y` — either may be left
//!   out when a column's name says what it is (`geo_lat`, `longitude`) — and
//!   optionally `color`, `size` (with `size_scale`, `"sqrt"` or `"log"`) and
//!   `tooltip`, a list of the columns its tooltip shows;
//! * a `card` shows one number: its `value` column (the first column when left
//!   out) from the query's first row, and takes no `x`, `y` or `series`;
//! * a `timeline` places one event per row along `x`, a time column, at its
//!   distance in time from the others, in a swim lane per value of an
//!   optional `series`; `caption` names the column that says what happened,
//!   and `tooltip` the columns shown on hover;
//! * `width` is how many of the dashboard's twelve columns a plot spans —
//!   plots fill a row left to right and wrap; 12 unless a card, which is 3;
//! * a `filter` block names a plot a click picks a value on — a `bar` (its
//!   bars), a `table` (its rows) or a `graph` (its nodes) — and the `column`
//!   whose value is picked (a bar's `x` when left out; a table names a
//!   result column, a graph a node property); a query reads it as `$name`,
//!   a predicate (see `filter.rs`). A Cypher query compares the expression
//!   the filter's `match` names (`match = "h.name"`);
//! * `query = query.latency` names a query block that exists;
//! * one optional `dashboard` block holds settings for the whole file:
//!   `timezone`, the zone every time with an offset is shown in (see
//!   `zone.rs`);
//! * `x`, `y`, `series` name result columns — as bare identifiers when the
//!   column allows it, as strings when it does not (`"Revenue (USD)"`).
//!
//! Everything here is checked without a graph. What a column name resolves
//! *to* — whether the query returns it, whether `y` is numeric — needs the
//! graph, and that half lives in `check.rs`.

use std::collections::HashSet;

use khonsu_core::Language;

use super::syntax::{self, Attr, Block, File, RefSite, Value};

/// The workbench plot types offered by the editor and validator:
/// nodes and relationships for `graph`, tabular rows for `table`, a headline
/// number for `card`, and static copy for `text`.
pub const PLOT_TYPES: &[&str] = &["graph", "table", "card", "text"];

/// Legacy DuckLocal BI/map/timeline plot types still accepted when opening
/// older `.dash` files so the desktop app can degrade them cleanly to tables.
pub const LEGACY_PLOT_TYPES: &[&str] = &[
    "line", "bar", "area", "scatter", "pie", "map", "timeline",
];

/// Whether `kind` is a removed legacy BI/map/timeline plot type.
pub fn is_legacy_plot_type(kind: &str) -> bool {
    LEGACY_PLOT_TYPES.contains(&kind)
}

fn is_known_plot_type(kind: &str) -> bool {
    PLOT_TYPES.contains(&kind) || LEGACY_PLOT_TYPES.contains(&kind)
}

/// The attributes a `timeline` takes besides type, query, title and width.
const TIMELINE_ATTRS: &[&str] = &["x", "series", "caption", "tooltip"];

/// The attributes only a `map` takes.
const MAP_ATTRS: &[&str] = &["lat", "lng", "color", "size", "size_scale", "tooltip"];

/// The attributes only a `card` takes.
const CARD_ATTRS: &[&str] = &["value", "note", "tone"];

/// The attributes only a `graph` takes.
const GRAPH_ATTRS: &[&str] = &["caption", "group", "labels", "highlight", "colors"];

/// The attributes a `graph` shares with a `map`, read as node properties.
const GRAPH_MAP_ATTRS: &[&str] = &["color", "size"];

/// The named colors a `graph`'s `colors` may give a value, besides `#rrggbb`:
/// the card tones, and `muted` for what should recede.
pub const GRAPH_COLORS: &[&str] = &["accent", "good", "warning", "critical", "muted"];

/// Which node captions a `graph` draws: `auto` as many as fit, best
/// connected first; `all` every one, overlapping or not; `focus` only around
/// the hovered or picked node; `none` no captions.
pub const LABELS: &[&str] = &["auto", "all", "focus", "none"];

/// What hovering or picking a `graph` node does to the rest: `neighbors`
/// fades what is not next to it; `none` leaves every node as it was.
pub const HIGHLIGHTS: &[&str] = &["neighbors", "none"];

/// What a `card`'s `tone` may say: the series accent, or a status.
pub const TONES: &[&str] = &["accent", "good", "warning", "critical"];

/// A string attribute that must be one of `allowed`.
fn one_of(attr: &Attr, allowed: &[&str], name: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<String> {
    match string(attr, diagnostics) {
        Some(word) if allowed.contains(&word.as_str()) => Some(word),
        Some(word) => {
            diagnostics.push(Diagnostic::at_attr(attr, format!("Unknown {name}: {word:?}; one of {}", allowed.join(", "))));
            None
        }
        None => None,
    }
}

/// The dashboard's grid: a row is this many columns wide.
pub const GRID_COLUMNS: u8 = 12;

/// How a map's `size` may scale its points.
pub const SIZE_SCALES: &[&str] = &["sqrt", "log"];

/// The plot types a filter can pick a value on: a bar by its band, a table
/// by its row, a graph by its node.
pub const FILTER_PLOTS: &[&str] = &["bar", "table", "graph"];

/// Words that make a statement write. This is a diagnostic, not a guard:
/// dashboard queries run in a read transaction (`Graph::run_read`), where
/// HawDB refuses a write whatever the text looks like. Saying so at check
/// time names the query and the word.
const CYPHER_WRITES: &[&str] = &["CREATE", "MERGE", "DELETE", "DETACH", "SET", "REMOVE", "DROP", "ALTER", "CHECKPOINT"];
const SQL_WRITES: &[&str] = &["INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER", "TRUNCATE", "COPY", "GRANT"];

/// The first keyword in `text` that writes, outside strings and comments.
/// A property named like a keyword (`n.set`) is not one.
pub fn writing_keyword(language: Language, text: &str) -> Option<String> {
    let words = match language {
        Language::Cypher => CYPHER_WRITES,
        Language::Sql => SQL_WRITES,
    };
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            quote @ (b'\'' | b'"' | b'`') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    // Cypher escapes a quote with a backslash; SQL doubles
                    // it, which reads as two strings side by side.
                    i += if bytes[i] == b'\\' && language == Language::Cypher && quote != b'`' { 2 } else { 1 };
                }
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') && language == Language::Sql => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let after_dot = start > 0 && bytes[start - 1] == b'.';
                let word = text[start..i].to_ascii_uppercase();
                if !after_dot && words.contains(&word.as_str()) {
                    return Some(word);
                }
            }
            _ => i += 1,
        }
    }
    None
}
#[derive(Debug, Clone)]
pub struct Spec {
    pub queries: Vec<Query>,
    pub plots: Vec<Plot>,
    pub filters: Vec<Filter>,
    /// The `dashboard` block's `timezone`, as written and known to parse.
    pub timezone: Option<String>,
    /// Where every block and attribute sits in the source, in source order,
    /// for `Spec::locate`.
    sites: Vec<Site>,
}

#[derive(Debug, Clone)]
pub struct Query {
    pub name: String,
    /// The statement: Cypher or PostgreSQL SQL, as `language` says.
    pub text: String,
    pub language: Language,
    /// Line and column of the block's kind keyword.
    pub line: usize,
    pub col: usize,
    /// The kind keyword's span: where the block starts.
    pub span: (usize, usize),
    /// The quoted name's span, quotes included: the definition target.
    pub name_span: (usize, usize),
}

#[derive(Debug, Clone)]
pub struct Plot {
    pub name: String,
    pub kind: String,
    /// The name of the query block this plot draws.
    pub query: String,
    pub x: String,
    pub y: Option<String>,
    pub series: Option<String>,
    pub title: Option<String>,
    /// A `map`'s coordinate columns; `None` finds them by name.
    pub lat: Option<String>,
    pub lng: Option<String>,
    /// The column a `map` colors its points by; `None` picks one.
    pub color: Option<String>,
    /// The numeric column a `map` sizes its points by, and the scale:
    /// `"sqrt"` (the default, area follows value) or `"log"`.
    pub size: Option<String>,
    pub size_scale: Option<String>,
    /// The columns a `map`'s tooltip lists; `None` picks the numbers.
    pub tooltip: Option<Vec<String>>,
    /// The column a `card` shows; `None` shows the first.
    pub value: Option<String>,
    /// The line under a `card`'s value.
    pub note: Option<Note>,
    /// A `card`'s colour, one of [`TONES`]; `None` is plain ink.
    pub tone: Option<String>,
    /// A `text` panel's words under its title.
    pub text: Option<String>,
    /// The node property a `graph` shows under each node; `None` picks a
    /// name-like one.
    pub caption: Option<String>,
    /// The node property a `graph` groups nodes by; `None` draws no groups.
    pub group: Option<String>,
    /// A `graph`'s captions, one of [`LABELS`]; `None` is `auto`.
    pub labels: Option<String>,
    /// A `graph`'s focus, one of [`HIGHLIGHTS`]; `None` is `neighbors`.
    pub highlight: Option<String>,
    /// A `graph`'s fixed colors for values of its `color` property: each a
    /// value and one of [`GRAPH_COLORS`] or `#rrggbb`. Empty when not set.
    pub colors: Vec<(String, String)>,
    /// Grid columns spanned as written; `Plot::width` applies the default.
    pub width: Option<u8>,
    /// Line and column of the block's kind keyword.
    pub line: usize,
    pub col: usize,
    /// The kind keyword's span: where the block starts.
    pub span: (usize, usize),
    /// The quoted name's span, quotes included: the definition target.
    pub name_span: (usize, usize),
}

/// A `card`'s note: words as written, or a column's value from the row the
/// card shows — so "Sat, Jul 11" can come from the same query as its number.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Text(String),
    Column(String),
}

/// A value a click on one plot picks, for the queries that read `$name`.
#[derive(Debug, Clone)]
pub struct Filter {
    pub name: String,
    /// The plot block the value is picked on.
    pub plot: String,
    /// The column picked and compared: as written, or the bar's `x`. Empty
    /// only while the file has diagnostics.
    pub column: String,
    /// The Cypher expression a Cypher query compares the pick with, such as
    /// `h.name`. SQL queries compare `column` itself.
    pub match_expr: Option<String>,
    /// Each click adds its value to the pick or takes it out, and a query
    /// reads any of them: `$name` is `IN [...]`.
    pub multiple: bool,
    pub line: usize,
    pub col: usize,
    pub span: (usize, usize),
    pub name_span: (usize, usize),
}

impl Spec {
    /// The filters a query reads, by name, in the order its SQL names them.
    /// The column each filter `query` reads compares, for its `$name` to
    /// stand for a predicate whether or not anything is picked.
    pub fn targets_of(&self, query: &Query) -> std::collections::HashMap<String, super::filter::Target> {
        self.filters_of(query)
            .into_iter()
            .map(|f| (f.name.clone(), super::filter::Target { column: f.column.clone() }))
            .collect()
    }

    pub fn filters_of(&self, query: &Query) -> Vec<&Filter> {
        let mut used: Vec<&Filter> = Vec::new();
        for placeholder in super::filter::placeholders_in(&query.text, query.language) {
            if let Some(filter) = self.filters.iter().find(|f| f.name == placeholder.name) {
                if !used.iter().any(|f| f.name == filter.name) {
                    used.push(filter);
                }
            }
        }
        used
    }
}

/// One thing wrong with the file, with its line, column, and span. Semantic
/// checking collects rather than fails fast: a dashboard being written has
/// all its mistakes worth saying in one pass.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub line: usize,
    // Only tests read it: the text output and the LSP use line and span.
    #[cfg_attr(not(test), allow(dead_code))]
    pub col: usize,
    pub span: (usize, usize),
    pub message: String,
}

impl Diagnostic {
    /// At an attribute's name: the precise thing that is wrong.
    fn at_attr(attr: &Attr, message: impl Into<String>) -> Self {
        Self {
            line: attr.line,
            col: attr.col,
            span: attr.name_span,
            message: message.into(),
        }
    }

    /// At a block's kind keyword: the fallback when the block as a whole is
    /// to blame and nothing inside it can be pointed at.
    fn at_block(block: &Block, message: impl Into<String>) -> Self {
        Self {
            line: block.line,
            col: block.col,
            span: block.kind_span,
            message: message.into(),
        }
    }
}

/// Where one block and its attributes sit in the source: the data
/// `Spec::locate` scans. Built from the syntax tree, kept in source order.
#[derive(Debug, Clone)]
struct Site {
    kind: String,
    name: String,
    name_span: (usize, usize),
    /// Line and column of the kind keyword.
    line: usize,
    col: usize,
    /// Line of the closing brace: with `line`, the block's extent.
    end_line: usize,
    attrs: Vec<AttrSite>,
}

#[derive(Debug, Clone)]
struct AttrSite {
    name: String,
    /// Line and column of the attribute's name: its column range is
    /// `col .. col + name.len()` (names are ASCII identifiers).
    line: usize,
    col: usize,
    refs: Vec<RefSite>,
}

/// What a position in the source points at: the innermost named thing under
/// the cursor, for the editor features (hover, definition, completion) that
/// build on this.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    /// On one segment of a reference like `query.latency`: the block and
    /// attribute holding it, every segment's name, which segment the cursor
    /// is on, and that segment's byte span.
    Ref {
        block: String,
        attr: String,
        segments: Vec<String>,
        segment: usize,
        span: (usize, usize),
    },
    /// On an attribute's name.
    Attr { block: String, name: String },
    /// Anywhere else inside a block — header, values, heredocs, whitespace.
    /// The name span is the block's definition target.
    Block {
        kind: String,
        name: String,
        name_span: (usize, usize),
    },
}

impl Plot {
    /// How many of the grid's columns this plot spans: as written, or a
    /// quarter row for a card and the whole row for everything else.
    pub fn width(&self) -> u8 {
        self.width
            .unwrap_or(if self.kind == "card" { 3 } else { GRID_COLUMNS })
    }
}

impl Spec {
    /// The innermost named thing at `(line, col)` — both 1-based, columns in
    /// characters — or `None` outside every block. A linear scan; spec files
    /// are small. Usage:
    ///
    /// ```text
    /// // cursor on `latency` of `query = query.latency` inside plot "p":
    /// spec.locate(11, 20)
    /// // → Some(Hit::Ref { block: "p", attr: "query",
    /// //      segments: ["query", "latency"], segment: 1, span })
    /// // cursor on an attribute name:        Some(Hit::Attr { .. })
    /// // elsewhere inside a block:           Some(Hit::Block { .. })
    /// // between or outside blocks:          None
    /// ```
    pub fn locate(&self, line: usize, col: usize) -> Option<Hit> {
        let site = self
            .sites
            .iter()
            .find(|s| (s.line, s.col) <= (line, col) && line <= s.end_line)?;
        for attr in &site.attrs {
            if attr.line == line && col >= attr.col && col < attr.col + attr.name.len() {
                return Some(Hit::Attr {
                    block: site.name.clone(),
                    name: attr.name.clone(),
                });
            }
            for reference in &attr.refs {
                for (index, segment) in reference.segments.iter().enumerate() {
                    if segment.line == line
                        && col >= segment.col
                        && col < segment.col + segment.name.len()
                    {
                        return Some(Hit::Ref {
                            block: site.name.clone(),
                            attr: attr.name.clone(),
                            segments: reference.segments.iter().map(|s| s.name.clone()).collect(),
                            segment: index,
                            span: segment.span,
                        });
                    }
                }
            }
        }
        Some(Hit::Block {
            kind: site.kind.clone(),
            name: site.name.clone(),
            name_span: site.name_span,
        })
    }
}

pub fn validate(file: &File) -> Result<Spec, Vec<Diagnostic>> {
    let (spec, diagnostics) = validate_partial(file);
    if diagnostics.is_empty() {
        Ok(spec)
    } else {
        Err(diagnostics)
    }
}

/// The spec as far as it goes, with what is wrong with it: each flawed block
/// left out, every other block kept. `check` goes on to run the queries that
/// made it in and check their plots' columns, so one run lists every mistake
/// rather than one stage of them at a time.
pub fn validate_partial(file: &File) -> (Spec, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let mut queries = Vec::new();
    let mut plots = Vec::new();
    let mut sites = Vec::new();
    let mut query_names: HashSet<String> = HashSet::new();
    let mut plot_names: HashSet<String> = HashSet::new();
    let mut filters = Vec::new();
    let mut filter_names: HashSet<String> = HashSet::new();
    let mut timezone = None;
    let mut dashboard_seen = false;

    for block in &file.blocks {
        match block.kind.as_str() {
            "dashboard" => {
                if std::mem::replace(&mut dashboard_seen, true) {
                    diagnostics.push(Diagnostic::at_block(block, "A file holds one dashboard block"));
                }
                timezone = dashboard(block, &mut diagnostics);
            }
            // DuckLocal reads data files through `source` blocks; a KhonsuGraph
            // dashboard reads the graph, which data sources fill.
            "source" => diagnostics.push(Diagnostic::at_block(
                block,
                "Unknown block: \"source\"; a KhonsuGraph dashboard reads the open graph. Bring files in with a data source (khonsu source add), then query them",
            )),
            "query" => {
                if !query_names.insert(block.name.clone()) {
                    diagnostics.push(Diagnostic::at_block(
                        block,
                        format!("Duplicate query name: {:?}", block.name),
                    ));
                }
                if let Some(q) = query(block, &mut diagnostics) {
                    sites.push(site(block, q.name_span));
                    queries.push(q);
                }
            }
            "plot" => {
                if !plot_names.insert(block.name.clone()) {
                    diagnostics.push(Diagnostic::at_block(
                        block,
                        format!("Duplicate plot name: {:?}", block.name),
                    ));
                }
                if let Some(p) = plot(block, &mut diagnostics) {
                    sites.push(site(block, p.name_span));
                    plots.push(p);
                }
            }
            "filter" => {
                if !filter_names.insert(block.name.clone()) {
                    diagnostics.push(Diagnostic::at_block(
                        block,
                        format!("Duplicate filter name: {:?}", block.name),
                    ));
                }
                let f = filter(block, &mut diagnostics);
                sites.push(site(block, f.name_span));
                filters.push((f, block));
            }
            // `card "total" { … }` reads naturally, but a card is a plot.
            other if is_known_plot_type(other) => diagnostics.push(Diagnostic::at_block(
                block,
                format!(
                    "Unknown block: {other:?}; a {other} is a plot: plot {:?} {{ type = {other:?} … }}",
                    block.name
                ),
            )),
            other => diagnostics.push(Diagnostic::at_block(
                block,
                format!(
                    "Unknown block: {other:?}; the file holds query, plot and filter blocks, and one dashboard block"
                ),
            )),
        }
    }

    // References resolve against the names collected above — including a query
    // that was itself flawed, so one mistake does not cascade into another.
    // Plots were built in block order, one per plot block: walking the blocks
    // again pairs each plot with its own `query` attribute to point at.
    let mut plot_iter = plots.iter();
    for block in &file.blocks {
        if block.kind != "plot" {
            continue;
        }
        let plot = plot_iter.next().expect("one plot per plot block");
        if !plot.query.is_empty() && !query_names.contains(&plot.query) {
            let message = format!(
                "plot {:?} draws query {:?}, which the file does not define",
                plot.name, plot.query
            );
            let attr = block.attrs.iter().find(|a| a.name == "query");
            diagnostics.push(match attr {
                Some(attr) => Diagnostic::at_attr(attr, message),
                None => Diagnostic {
                    line: plot.line,
                    col: plot.col,
                    span: plot.span,
                    message,
                },
            });
        }
    }

    // A filter picks on a plot that exists and can be picked on; a bar's
    // column defaults to its x, a table has no such default.
    for (filter, block) in filters.iter_mut() {
        let at_plot = |message: String| match block.attrs.iter().find(|a| a.name == "plot") {
            Some(attr) => Diagnostic::at_attr(attr, message),
            None => Diagnostic::at_block(block, message),
        };
        if filter.plot.is_empty() {
            continue; // its own diagnostic already says so
        }
        let Some(plot) = plots.iter().find(|p| p.name == filter.plot) else {
            diagnostics.push(at_plot(format!(
                "filter {:?} picks on plot {:?}, which the file does not define",
                filter.name, filter.plot
            )));
            continue;
        };
        if !plot.kind.is_empty() && !FILTER_PLOTS.contains(&plot.kind.as_str()) {
            diagnostics.push(at_plot(format!(
                "filter {:?} picks on plot {:?}, a {}; a value is picked on a {} plot",
                filter.name,
                plot.name,
                plot.kind,
                FILTER_PLOTS.join(" or ")
            )));
            continue;
        }
        if filter.column.is_empty() {
            if plot.kind == "bar" {
                filter.column = plot.x.clone();
            } else if plot.kind == "table" {
                diagnostics.push(Diagnostic::at_block(
                    block,
                    format!(
                        "filter {:?} picks on table {:?}: name the column a row gives, column = some_column",
                        filter.name, plot.name
                    ),
                ));
            } else if plot.kind == "graph" {
                diagnostics.push(Diagnostic::at_block(
                    block,
                    format!(
                        "filter {:?} picks on graph {:?}: name the node property a click gives, column = name",
                        filter.name, plot.name
                    ),
                ));
            }
        }
    }
    let filters: Vec<Filter> = filters.into_iter().map(|(f, _)| f).collect();

    // Every `$name` a query reads is a filter the file defines.
    for query in &queries {
        let at_statement = |message: String| {
            let block = file
                .blocks
                .iter()
                .find(|b| b.kind == "query" && b.name == query.name);
            match block.and_then(|b| b.attrs.iter().find(|a| a.name == "sql" || a.name == "cypher")) {
                Some(attr) => Diagnostic::at_attr(attr, message),
                None => Diagnostic {
                    line: query.line,
                    col: query.col,
                    span: query.span,
                    message,
                },
            }
        };
        for problem in super::filter::placement_problems(&query.text, query.language) {
            diagnostics.push(at_statement(format!("query {:?}: {problem}", query.name)));
        }
        for placeholder in super::filter::placeholders_in(&query.text, query.language) {
            let filter = filters.iter().find(|f| f.name == placeholder.name);
            if let Some(filter) = filter {
                if query.language == Language::Cypher && filter.match_expr.is_none() {
                    diagnostics.push(at_statement(format!(
                        "Cypher query {:?} reads ${}: give filter {:?} the expression to compare, match = \"n.{}\"",
                        query.name, placeholder.name, placeholder.name, filter.column
                    )));
                }
            }
            if filter.is_none() {
                let block = file
                    .blocks
                    .iter()
                    .find(|b| b.kind == "query" && b.name == query.name);
                let message = format!(
                    "query {:?} reads ${}, but no filter block is named {:?}",
                    query.name, placeholder.name, placeholder.name
                );
                diagnostics.push(
                    match block.and_then(|b| b.attrs.iter().find(|a| a.name == "sql" || a.name == "cypher")) {
                        Some(attr) => Diagnostic::at_attr(attr, message),
                        None => Diagnostic {
                            line: query.line,
                            col: query.col,
                            span: query.span,
                            message,
                        },
                    },
                );
            }
        }
    }

    (
        Spec {
            queries,
            plots,
            filters,
            timezone,
            sites,
        },
        diagnostics,
    )
}

fn site(block: &Block, name_span: (usize, usize)) -> Site {
    Site {
        kind: block.kind.clone(),
        name: block.name.clone(),
        name_span,
        line: block.line,
        col: block.col,
        end_line: block.end_line,
        attrs: block
            .attrs
            .iter()
            .map(|attr| AttrSite {
                name: attr.name.clone(),
                line: attr.line,
                col: attr.col,
                refs: attr.refs.clone(),
            })
            .collect(),
    }
}

fn filter(block: &Block, diagnostics: &mut Vec<Diagnostic>) -> Filter {
    // `$name` in SQL ends at the first character that is not a letter, digit
    // or underscore, so the name must be made of nothing else.
    let mut chars = block.name.chars();
    let identifier = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !identifier {
        diagnostics.push(Diagnostic::at_block(
            block,
            format!(
                "filter {:?}: a query reads a filter as $name, so its name is letters, digits and _, not starting with a digit",
                block.name
            ),
        ));
    }
    let mut plot = None;
    let mut column_name = None;
    let mut match_expr = None;
    let mut multiple = false;
    let mut seen: HashSet<&str> = HashSet::new();
    for attr in &block.attrs {
        if !seen.insert(attr.name.as_str()) {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("Duplicate attribute: {}", attr.name),
            ));
            continue;
        }
        match attr.name.as_str() {
            "plot" => match &attr.value {
                Value::Ref(segments) if segments.len() == 2 && segments[0] == "plot" => {
                    plot = Some(segments[1].clone())
                }
                _ => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    "plot names the plot a value is picked on: plot = plot.some_name",
                )),
            },
            "column" => column_name = column(attr, diagnostics),
            "match" => match string(attr, diagnostics) {
                Some(text) if !text.trim().is_empty() => match_expr = Some(text.trim().to_string()),
                Some(_) => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    "match is the Cypher expression a pick is compared with, such as \"h.name\"; it is empty",
                )),
                None => {}
            },
            "multiple" => match &attr.value {
                Value::Bool(value) => multiple = *value,
                _ => diagnostics.push(Diagnostic::at_attr(attr, "multiple is true or false")),
            },
            other => diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("A filter block holds plot, column, match and multiple; unknown attribute: {other}"),
            )),
        }
    }
    if !seen.contains("plot") {
        diagnostics.push(Diagnostic::at_block(
            block,
            format!("filter block {:?} requires plot", block.name),
        ));
    }
    Filter {
        name: block.name.clone(),
        plot: plot.unwrap_or_default(),
        column: column_name.unwrap_or_default(),
        match_expr,
        multiple,
        line: block.line,
        col: block.col,
        span: block.kind_span,
        name_span: block.name_span,
    }
}

/// The `dashboard` block: settings for the whole file. Its name is a title for
/// whoever reads the file. Returns the `timezone`.
fn dashboard(block: &Block, diagnostics: &mut Vec<Diagnostic>) -> Option<String> {
    let mut timezone = None;
    for attr in &block.attrs {
        match attr.name.as_str() {
            "timezone" => match string(attr, diagnostics) {
                Some(zone) if crate::zone::Zone::parse(&zone).is_some() => timezone = Some(zone),
                Some(zone) => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!("Unknown timezone {zone:?}: an IANA name (\"Asia/Hong_Kong\"), \"UTC\", \"local\" or an offset (\"+08:00\")"),
                )),
                None => {}
            },
            other => diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("A dashboard block holds timezone; unknown attribute: {other}"),
            )),
        }
    }
    timezone
}

fn query(block: &Block, diagnostics: &mut Vec<Diagnostic>) -> Option<Query> {
    let mut statement: Option<(Language, String)> = None;
    let mut seen = 0;
    for attr in &block.attrs {
        let language = match attr.name.as_str() {
            "cypher" => Language::Cypher,
            "sql" => Language::Sql,
            other => {
                diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!("A query block holds one cypher or sql attribute; unknown attribute: {other}"),
                ));
                continue;
            }
        };
        seen += 1;
        if seen > 1 {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                "A query block holds one statement: cypher or sql, not both",
            ));
            continue;
        }
        match &attr.value {
            Value::Heredoc(text) | Value::Str(text) => statement = Some((language, text.clone())),
            _ => diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("{} is a heredoc or a string", attr.name),
            )),
        }
    }
    if seen == 0 {
        diagnostics.push(Diagnostic::at_block(
            block,
            format!("query block {:?} requires cypher or sql", block.name),
        ));
    }
    let (language, text) = statement.unwrap_or((Language::Cypher, String::new()));
    if !text.is_empty() {
        if let Some(word) = writing_keyword(language, &text) {
            let attr = block.attrs.iter().find(|a| a.name == "cypher" || a.name == "sql");
            let message = format!(
                "query {:?} writes ({word}); a dashboard only reads the graph",
                block.name
            );
            diagnostics.push(match attr {
                Some(attr) => Diagnostic::at_attr(attr, message),
                None => Diagnostic::at_block(block, message),
            });
        }
    }
    // A flawed block still joins the model — with an empty statement — so
    // that one mistake does not cascade into every plot that references it.
    // Nothing runs while diagnostics are pending.
    Some(Query {
        name: block.name.clone(),
        text,
        language,
        line: block.line,
        col: block.col,
        span: block.kind_span,
        name_span: block.name_span,
    })
}

fn plot(block: &Block, diagnostics: &mut Vec<Diagnostic>) -> Option<Plot> {
    let mut kind = None;
    let mut query = None;
    let mut x = None;
    let mut y = None;
    let mut series = None;
    let mut title = None;
    let mut lat = None;
    let mut lng = None;
    let mut color = None;
    let mut size = None;
    let mut size_scale = None;
    let mut tooltip = None;
    let mut value = None;
    let mut note = None;
    let mut tone = None;
    let mut text = None;
    let mut caption = None;
    let mut group = None;
    let mut labels = None;
    let mut highlight = None;
    let mut colors = Vec::new();
    let mut width = None;
    let mut seen: HashSet<&str> = HashSet::new();
    for attr in &block.attrs {
        if !seen.insert(attr.name.as_str()) {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("Duplicate attribute: {}", attr.name),
            ));
            continue;
        }
        match attr.name.as_str() {
            "type" => match string(attr, diagnostics) {
                Some(text) if is_known_plot_type(text.as_str()) => kind = Some(text),
                Some(text) => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!(
                        "Unknown plot type: {text:?}; one of {}",
                        PLOT_TYPES.join(", ")
                    ),
                )),
                None => {}
            },
            "query" => match &attr.value {
                Value::Ref(segments)
                    if segments.len() == 2 && segments[0] == "query" =>
                {
                    query = Some(segments[1].clone())
                }
                _ => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    "query names a query block: query = query.some_name",
                )),
            },
            "x" => x = column(attr, diagnostics),
            "y" => y = column(attr, diagnostics),
            "series" => series = column(attr, diagnostics),
            "title" => title = string(attr, diagnostics),
            "lat" => lat = column(attr, diagnostics),
            "lng" => lng = column(attr, diagnostics),
            "color" => color = column(attr, diagnostics),
            "size" => size = column(attr, diagnostics),
            "size_scale" => match string(attr, diagnostics) {
                Some(text) if SIZE_SCALES.contains(&text.as_str()) => size_scale = Some(text),
                Some(text) => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!(
                        "Unknown size_scale: {text:?}; one of {}",
                        SIZE_SCALES.join(", ")
                    ),
                )),
                None => {}
            },
            "tooltip" => tooltip = columns(attr, diagnostics),
            "value" => value = column(attr, diagnostics),
            // A string is the note itself; a bare identifier names a column.
            "note" => match &attr.value {
                Value::Str(words) => note = Some(Note::Text(words.clone())),
                _ => note = column(attr, diagnostics).map(Note::Column),
            },
            "tone" => match string(attr, diagnostics) {
                Some(word) if TONES.contains(&word.as_str()) => tone = Some(word),
                Some(word) => diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!("Unknown tone: {word:?}; one of {}", TONES.join(", ")),
                )),
                None => {}
            },
            // A paragraph reads better as a heredoc; its lines are kept.
            "text" => match &attr.value {
                Value::Heredoc(words) => text = Some(words.trim().to_string()),
                _ => text = string(attr, diagnostics),
            },
            "width" => width = grid_width(attr, diagnostics),
            "caption" => caption = column(attr, diagnostics),
            "group" => group = column(attr, diagnostics),
            "labels" => labels = one_of(attr, LABELS, "labels", diagnostics),
            "highlight" => highlight = one_of(attr, HIGHLIGHTS, "highlight", diagnostics),
            "colors" => colors = color_map(attr, diagnostics),
            other => diagnostics.push(Diagnostic::at_attr(
                attr,
                format!(
                    "A plot block holds type, query, x, y, series, title, width, for a map lat, lng, color, size, size_scale, tooltip, for a card value, note, tone, for a graph caption, group, labels, highlight, color, colors and size, for a timeline caption, and for a text panel text; unknown attribute: {other}"
                ),
            )),
        }
    }
    let kind_name = kind.clone().unwrap_or_default();
    let is_map = kind_name == "map";
    let is_card = kind_name == "card";
    let is_text = kind_name == "text";
    let is_graph = kind_name == "graph";
    let is_timeline = kind_name == "timeline";
    // Attributes the type has no use for are mistakes, not no-ops: a map's
    // `x` or a line's `lat` says the author expects something that will not
    // happen.
    for attr in &block.attrs {
        let name = attr.name.as_str();
        let misplaced = if is_text {
            (!matches!(name, "type" | "title" | "text" | "width")).then(|| {
                format!(
                    "A text panel holds a title and text, and draws no query; it takes no {name}"
                )
            })
        } else if name == "text" && !kind_name.is_empty() {
            Some(format!(
                "text is for text panels; this plot is a {kind_name} (its label is title)"
            ))
        } else if is_timeline {
            (!matches!(name, "type" | "query" | "title" | "width") && !TIMELINE_ATTRS.contains(&name)).then(|| {
                format!("A timeline places events by x (a time column), in lanes by series, captioned by caption, with tooltip columns; it takes no {name}")
            })
        } else if is_graph {
            (matches!(name, "x" | "y" | "series")
                || (MAP_ATTRS.contains(&name) && !GRAPH_MAP_ATTRS.contains(&name))
                || CARD_ATTRS.contains(&name))
            .then(|| {
                format!("A graph draws the nodes and relationships its query returns; it takes no {name}")
            })
        } else if !kind_name.is_empty() && GRAPH_ATTRS.contains(&name) {
            Some(format!("{name} is for graph plots; this plot is a {kind_name}"))
        } else if is_map {
            matches!(name, "x" | "y" | "series")
                .then(|| format!("A map plot places points by lat and lng; it takes no {name}"))
        } else if is_card && (matches!(name, "x" | "y" | "series") || MAP_ATTRS.contains(&name)) {
            Some(format!(
                "A card shows one value; it takes no {name} (name its column with value)"
            ))
        } else if !kind_name.is_empty() && MAP_ATTRS.contains(&name) {
            Some(format!(
                "{name} is for map plots; this plot is a {kind_name}"
            ))
        } else if !kind_name.is_empty() && !is_card && CARD_ATTRS.contains(&name) {
            Some(format!(
                "{name} is for card plots; this plot is a {kind_name}"
            ))
        } else if kind_name == "pie" && name == "series" {
            Some("A pie draws one series; it takes no series".to_string())
        } else {
            None
        };
        if let Some(message) = misplaced {
            diagnostics.push(Diagnostic::at_attr(attr, message));
        }
        if name == "colors" && color.is_none() && is_graph {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                "colors fixes the color of values of color; set color to a node property too",
            ));
        }
        if name == "size_scale" && size.is_none() && is_map {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                "size_scale says how size scales the points; set size to a numeric column too",
            ));
        }
    }
    // A table shows every column its query returns: it has no axis to name.
    let required: &[&str] = if is_text {
        &["type"]
    } else if is_map || is_card || is_graph || kind_name == "table" {
        &["type", "query"]
    } else {
        &["type", "query", "x"]
    };
    for &name in required {
        if !seen.contains(name) {
            diagnostics.push(Diagnostic::at_block(
                block,
                format!("plot block {:?} requires {name}", block.name),
            ));
        }
    }
    if is_text && !seen.contains("title") && !seen.contains("text") {
        diagnostics.push(Diagnostic::at_block(
            block,
            format!(
                "text panel {:?} shows nothing: give it a title, text, or both",
                block.name
            ),
        ));
    }
    // A present-but-invalid type already earned its own diagnostic; "requires"
    // is only for attributes never written. y is required once the type is
    // known to need one.
    let kind = kind.unwrap_or_default();
    if !kind.is_empty()
        && !matches!(kind.as_str(), "table" | "map" | "card" | "text" | "graph" | "timeline")
        && y.is_none()
    {
        diagnostics.push(Diagnostic::at_block(
            block,
            format!("plot block {:?} requires y", block.name),
        ));
    }
    Some(Plot {
        name: block.name.clone(),
        kind,
        query: query.unwrap_or_default(),
        x: x.unwrap_or_default(),
        y,
        series,
        title,
        lat,
        lng,
        color,
        size,
        size_scale,
        tooltip,
        value,
        note,
        tone,
        text,
        caption,
        group,
        labels,
        highlight,
        colors,
        width,
        line: block.line,
        col: block.col,
        span: block.kind_span,
        name_span: block.name_span,
    })
}

/// A plot's `width`: a whole number of grid columns, 1 to 12.
fn grid_width(attr: &Attr, diagnostics: &mut Vec<Diagnostic>) -> Option<u8> {
    let parsed = match &attr.value {
        Value::Number(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    match parsed {
        Some(n) if (1..=GRID_COLUMNS).contains(&n) => Some(n),
        _ => {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!(
                    "width is how many of the dashboard's {GRID_COLUMNS} columns the plot spans: a whole number from 1 to {GRID_COLUMNS}"
                ),
            ));
            None
        }
    }
}

/// A `graph`'s `colors`: `["confirmed=good", "open=#d03b3b"]`, each a value,
/// `=`, and a color from [`GRAPH_COLORS`] or `#rrggbb`. The last `=` splits,
/// so a value may hold one.
fn color_map(attr: &Attr, diagnostics: &mut Vec<Diagnostic>) -> Vec<(String, String)> {
    let shape = "colors is a list of \"value=color\": [\"confirmed=good\", \"open=#d03b3b\"]";
    let Value::List(items) = &attr.value else {
        diagnostics.push(Diagnostic::at_attr(attr, shape));
        return Vec::new();
    };
    let mut map = Vec::with_capacity(items.len());
    for item in items {
        let Value::Str(text) = item else {
            diagnostics.push(Diagnostic::at_attr(attr, shape));
            return Vec::new();
        };
        let Some((value, color)) = text.rsplit_once('=') else {
            diagnostics.push(Diagnostic::at_attr(attr, format!("{text:?} has no '='; {shape}")));
            continue;
        };
        let color = color.trim();
        if !is_graph_color(color) {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("Unknown color {color:?} for {value:?}; one of {} or #rrggbb", GRAPH_COLORS.join(", ")),
            ));
            continue;
        }
        map.push((value.trim().to_string(), color.to_string()));
    }
    map
}

/// One of [`GRAPH_COLORS`], or `#rrggbb`.
pub fn is_graph_color(color: &str) -> bool {
    GRAPH_COLORS.contains(&color)
        || color.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A list of column names: `[place, requests, "Unique IPs"]`, not empty.
fn columns(attr: &Attr, diagnostics: &mut Vec<Diagnostic>) -> Option<Vec<String>> {
    let Value::List(items) = &attr.value else {
        diagnostics.push(Diagnostic::at_attr(
            attr,
            format!("{} is a list of columns: [a, b, \"C d\"]", attr.name),
        ));
        return None;
    };
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Ref(segments) if segments.len() == 1 => names.push(segments[0].clone()),
            Value::Str(text) => names.push(text.clone()),
            _ => {
                diagnostics.push(Diagnostic::at_attr(
                    attr,
                    format!("{} lists columns: identifiers or strings", attr.name),
                ));
                return None;
            }
        }
    }
    if names.is_empty() {
        diagnostics.push(Diagnostic::at_attr(
            attr,
            format!(
                "{} lists at least one column; leave it out for the default",
                attr.name
            ),
        ));
        return None;
    }
    Some(names)
}

/// A column name, written as a bare identifier or — for the names SQL quoting
/// exists for — a string.
fn column(attr: &Attr, diagnostics: &mut Vec<Diagnostic>) -> Option<String> {
    match &attr.value {
        Value::Ref(segments) if segments.len() == 1 => Some(segments[0].clone()),
        Value::Ref(_) => {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!(
                    "{} names a column of the plot's query, not a reference",
                    attr.name
                ),
            ));
            None
        }
        Value::Str(text) => Some(text.clone()),
        _ => {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("{} names a column: an identifier or a string", attr.name),
            ));
            None
        }
    }
}

fn string(attr: &Attr, diagnostics: &mut Vec<Diagnostic>) -> Option<String> {
    match &attr.value {
        Value::Str(text) => Some(text.clone()),
        _ => {
            diagnostics.push(Diagnostic::at_attr(
                attr,
                format!("{} is a string in quotes", attr.name),
            ));
            None
        }
    }
}

/// A query's result columns as DuckDB describes them: `(name, type)` per
/// column, or why the describe failed.
pub type ColumnLookup<'a> = dyn Fn(&str) -> Result<Vec<(String, String)>, String> + 'a;

/// Column names DuckDB reports for a query, checked against what the plots
/// ask for. This is the half of checking that needs a live connection.
pub fn check_columns(spec: &Spec, columns: &ColumnLookup) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    // A filter picks its column's value from the row the click lands on, so
    // the picked plot's query must return it.
    for filter in &spec.filters {
        let Some(plot) = spec.plots.iter().find(|p| p.name == filter.plot) else {
            continue;
        };
        let Ok(available) = columns(&plot.query) else {
            continue; // the plot's own check reports the query
        };
        if !available
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case(&filter.column))
        {
            diagnostics.push(Diagnostic {
                line: filter.line,
                col: filter.col,
                span: filter.span,
                message: format!(
                    "filter {:?} picks column {:?}, which query {:?} (plot {:?}) does not return; it returns: {}",
                    filter.name,
                    filter.column,
                    plot.query,
                    plot.name,
                    available
                        .iter()
                        .map(|(name, _)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    for plot in &spec.plots {
        let Some(query) = spec.queries.iter().find(|q| q.name == plot.query) else {
            continue; // already reported by validate()
        };
        let available = match columns(&query.name) {
            Ok(columns) => columns,
            Err(message) => {
                diagnostics.push(Diagnostic {
                    line: query.line,
                    col: query.col,
                    span: query.span,
                    message: format!("query {:?}: {message}", query.name),
                });
                continue;
            }
        };
        let has = |name: &str| {
            available
                .iter()
                .any(|(column, _)| column.eq_ignore_ascii_case(name))
        };
        let returns = || {
            available
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        // A map may leave its coordinates to the column names; if the names
        // do not say, the plot has nothing to place.
        let (mut lat, mut lng) = (plot.lat.clone(), plot.lng.clone());
        if plot.kind == "map" && (lat.is_none() || lng.is_none()) {
            let (guess_lat, guess_lng) = crate::geo::guess_coordinate_columns(
                available.iter().map(|(name, _)| name.as_str()),
            );
            let guessed = |ix: Option<usize>| ix.map(|ix| available[ix].0.clone());
            lat = lat.or_else(|| guessed(guess_lat));
            lng = lng.or_else(|| guessed(guess_lng));
            for (name, found) in [("lat", &lat), ("lng", &lng)] {
                if found.is_none() {
                    diagnostics.push(Diagnostic {
                        line: plot.line,
                        col: plot.col,
                        span: plot.span,
                        message: format!(
                            "map plot {:?} names no {name}, and no column of query {:?} looks like one; set {name} to one of: {}",
                            plot.name,
                            query.name,
                            returns()
                        ),
                    });
                }
            }
        }
        let x = !matches!(plot.kind.as_str(), "map" | "card") && !plot.x.is_empty();
        let x = x.then_some(plot.x.as_str());
        // A graph's color and size are node properties, not result columns.
        let node_property = plot.kind == "graph";
        for (name, column) in [
            ("x", x),
            ("y", plot.y.as_deref()),
            ("series", plot.series.as_deref()),
            ("lat", plot.lat.as_deref()),
            ("lng", plot.lng.as_deref()),
            ("color", plot.color.as_deref().filter(|_| !node_property)),
            ("size", plot.size.as_deref().filter(|_| !node_property)),
            ("value", plot.value.as_deref()),
            ("caption", plot.caption.as_deref().filter(|_| plot.kind == "timeline")),
            (
                "note",
                match &plot.note {
                    Some(Note::Column(column)) => Some(column.as_str()),
                    _ => None,
                },
            ),
        ]
        .into_iter()
        .chain(
            plot.tooltip
                .iter()
                .flatten()
                .map(|column| ("tooltip", Some(column.as_str()))),
        )
        .filter_map(|(name, column)| column.map(|c| (name, c)))
        {
            if !has(column) {
                diagnostics.push(Diagnostic {
                    line: plot.line,
                    col: plot.col,
                    span: plot.span,
                    message: format!(
                        "plot {:?} uses {name} = {column:?}, which query {:?} does not return; it returns: {}",
                        plot.name,
                        query.name,
                        available
                            .iter()
                            .map(|(name, _)| name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
            }
        }
        // Coordinates that are not numbers place nothing, and a map's size
        // that is not numeric sizes nothing. A graph's `size` is a node
        // property, not a result column, so it must not be checked here.
        if plot.kind == "map" {
            for (name, column) in [("lat", &lat), ("lng", &lng), ("size", &plot.size)] {
                let Some(column) = column else { continue };
                if let Some((_, ty)) = available
                    .iter()
                    .find(|(c, _)| c.eq_ignore_ascii_case(column))
                {
                    if !is_numeric(ty) {
                        diagnostics.push(Diagnostic {
                            line: plot.line,
                            col: plot.col,
                            span: plot.span,
                            message: format!(
                                "map plot {:?} uses {name} = {column:?} ({ty}), which is not numeric",
                                plot.name
                            ),
                        });
                    }
                }
            }
        }
        // A plotted y that is not a number draws nothing worth looking at.
        if plot.kind == "card" && available.is_empty() {
            diagnostics.push(Diagnostic {
                line: plot.line,
                col: plot.col,
                span: plot.span,
                message: format!(
                    "card {:?}: query {:?} returns no columns to show",
                    plot.name, query.name
                ),
            });
        }
        if plot.kind != "table" {
            if let Some(y) = &plot.y {
                if let Some((_, ty)) = available
                    .iter()
                    .find(|(column, _)| column.eq_ignore_ascii_case(y))
                {
                    if !is_numeric(ty) {
                        diagnostics.push(Diagnostic {
                            line: plot.line,
                            col: plot.col,
                            span: plot.span,
                            message: format!(
                                "plot {:?} draws y = {y:?} ({ty}), which is not numeric",
                                plot.name
                            ),
                        });
                    }
                }
            }
        }
    }
    diagnostics
}

/// Column types are what `check` observed in the values (see `check.rs`):
/// a column every non-null value of which is a number, or that held only
/// nulls and so cannot be judged.
fn is_numeric(ty: &str) -> bool {
    if matches!(ty, "number" | "null") {
        return true;
    }
    // DuckDB's names, which the tests carried over from DuckLocal use.
    let ty = ty.to_ascii_uppercase();
    ["TINYINT", "SMALLINT", "INTEGER", "BIGINT", "HUGEINT", "FLOAT", "DOUBLE", "DECIMAL"]
        .iter()
        .any(|prefix| ty.starts_with(prefix))
}

/// Keep the syntax module's types reachable as one tree for callers.
pub fn parse(source: &str) -> Result<File, syntax::SyntaxError> {
    syntax::parse(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate_ok(source: &str) -> Spec {
        let file = syntax::parse(source).unwrap();
        match validate(&file) {
            Ok(spec) => spec,
            Err(diagnostics) => panic!(
                "{}",
                diagnostics
                    .iter()
                    .map(|d| format!("line {}: {}", d.line, d.message))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        }
    }

    #[test]
    fn a_writing_word_is_found_past_escaped_quotes_and_comments() {
        let cypher = |text: &str| writing_keyword(Language::Cypher, text);
        // The `\'` used to end the string early, hiding everything up to the next quote.
        assert_eq!(cypher(r"MATCH (n) WHERE n.name <> 'a\'b' SET n.pwned = 'x\''").as_deref(), Some("SET"));
        assert_eq!(cypher(r"MATCH (n) WHERE n.name = 'a\\' SET n.x = 1").as_deref(), Some("SET"));
        assert_eq!(cypher("MATCH (n) /* quiet ' */ DELETE n /* ' */").as_deref(), Some("DELETE"));
        assert_eq!(cypher(r"MATCH (n) WHERE n.note = 'don\'t SET this' RETURN n.set, n // CREATE"), None);
        assert_eq!(cypher("MATCH (n) WHERE n.name = '中文 SET' RETURN n /* MERGE */"), None);
        // SQL doubles a quote; a backslash there is a character like any other.
        assert_eq!(writing_keyword(Language::Sql, r"SELECT 'it''s \' ; DROP TABLE t").as_deref(), Some("DROP"));
        assert_eq!(writing_keyword(Language::Sql, "SELECT 'it''s DROP' AS x -- DELETE\nFROM t"), None);
        // An unfinished string or comment ends the scan.
        assert_eq!(cypher(r"MATCH (n) RETURN 'open \"), None);
        assert_eq!(cypher("MATCH (n) RETURN n /* open"), None);
    }

    fn validate_err(source: &str) -> Vec<Diagnostic> {
        let file = syntax::parse(source).unwrap();
        validate(&file).expect_err("the spec should not validate")
    }

    const FILTERED: &str = r#"
query "by_channel" { sql = "SELECT channel, sum(revenue) AS revenue FROM orders GROUP BY 1" }
query "daily" { sql = "SELECT date, sum(orders) AS orders FROM orders WHERE $channel GROUP BY 1" }
query "rows" { sql = "SELECT id, channel FROM orders" }
plot "channels" {
  type = "bar"
  query = query.by_channel
  x = channel
  y = revenue
}
plot "list" {
  type = "table"
  query = query.rows
}
plot "daily" {
  type = "line"
  query = query.daily
  x = date
  y = orders
}
filter "channel" { plot = plot.channels }
filter "picked" {
  plot = plot.list
  column = id
}
"#;

    #[test]
    fn a_filter_picks_on_a_bar_or_a_table_and_queries_read_it() {
        let spec = validate_ok(FILTERED);
        assert_eq!(spec.filters.len(), 2);
        // A bar's column defaults to its x; a table's is as written.
        assert_eq!(spec.filters[0].column, "channel");
        assert_eq!(spec.filters[1].column, "id");
        let daily = spec.queries.iter().find(|q| q.name == "daily").unwrap();
        let used: Vec<&str> = spec
            .filters_of(daily)
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(used, ["channel"]);
    }

    #[test]
    fn filter_mistakes_are_named() {
        let unknown = FILTERED.replace("WHERE $channel", "WHERE $chanel");
        let messages: Vec<String> = validate_err(&unknown)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("$chanel") && m.contains("no filter block")),
            "{messages:?}"
        );

        let on_a_line = FILTERED.replace("plot = plot.channels", "plot = plot.daily");
        let messages: Vec<String> = validate_err(&on_a_line)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("a line")),
            "{messages:?}"
        );

        let missing = FILTERED.replace("plot = plot.channels", "plot = plot.nope");
        let messages: Vec<String> = validate_err(&missing)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("does not define")),
            "{messages:?}"
        );

        let table_without_column = FILTERED.replace("  column = id\n", "");
        let messages: Vec<String> = validate_err(&table_without_column)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("name the column")),
            "{messages:?}"
        );

        let bad_name = FILTERED.replace("filter \"channel\"", "filter \"sales-channel\"");
        let messages: Vec<String> = validate_err(&bad_name)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("letters, digits")),
            "{messages:?}"
        );
    }

    #[test]
    fn a_filter_column_the_picked_query_lacks_is_caught_with_a_database() {
        let spec = validate_ok(&FILTERED.replace("column = id", "column = nope"));
        let lookup = |name: &str| -> Result<Vec<(String, String)>, String> {
            Ok(match name {
                "by_channel" => vec![
                    ("channel".into(), "VARCHAR".into()),
                    ("revenue".into(), "DOUBLE".into()),
                ],
                "rows" => vec![
                    ("id".into(), "BIGINT".into()),
                    ("channel".into(), "VARCHAR".into()),
                ],
                _ => vec![
                    ("date".into(), "DATE".into()),
                    ("orders".into(), "BIGINT".into()),
                ],
            })
        };
        let messages: Vec<String> = check_columns(&spec, &lookup)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("\"nope\""), "{messages:?}");
    }

    const GOOD: &str = r#"
query "latency" {
  sql = <<SQL
    SELECT timestamp, service, avg(latency) AS latency FROM logs
    GROUP BY timestamp, service
  SQL
}

plot "latency" {
  type   = "line"
  query  = query.latency
  x      = timestamp
  y      = latency
  series = service
  title  = "Latency by service"
}

plot "raw" {
  type  = "table"
  query = query.latency
  x     = timestamp
}
"#;

    #[test]
    fn a_graph_takes_a_caption_and_a_group_and_other_plots_do_not() {
        let source = r#"
query "people" { cypher = "MATCH (a:Person)-[r:KNOWS]->(b:Person) RETURN a, r, b" }
plot "web" {
  type    = "graph"
  query   = query.people
  caption = name
  group   = community
}
"#;
        let spec = validate_ok(source);
        assert_eq!(spec.plots[0].caption.as_deref(), Some("name"));
        assert_eq!(spec.plots[0].group.as_deref(), Some("community"));
        let wrong = validate_err(&source.replace("\"graph\"", "\"table\""));
        assert!(wrong.iter().any(|d| d.message.contains("group is for graph plots")), "{wrong:?}");
    }

    #[test]
    fn a_graph_colors_and_sizes_its_nodes_by_property() {
        let source = r#"
query "hosts" { cypher = "MATCH (a:Host)-[r:CALLS]->(b:Host) RETURN a, r, b" }
plot "web" {
  type   = "graph"
  query  = query.hosts
  group  = team
  color  = status
  colors = ["rotated=good", "exposed=critical", "a=b=#0ca30c"]
  size   = requests
}
"#;
        let spec = validate_ok(source);
        let plot = &spec.plots[0];
        assert_eq!(plot.color.as_deref(), Some("status"));
        assert_eq!(plot.size.as_deref(), Some("requests"));
        assert_eq!(
            plot.colors,
            vec![
                ("rotated".to_string(), "good".to_string()),
                ("exposed".to_string(), "critical".to_string()),
                ("a=b".to_string(), "#0ca30c".to_string()),
            ]
        );

        let unknown = validate_err(&source.replace("exposed=critical", "exposed=red"));
        assert!(unknown.iter().any(|d| d.message.contains("Unknown color \"red\"")), "{unknown:?}");
        let alone = validate_err(&source.replace("  color  = status\n", ""));
        assert!(alone.iter().any(|d| d.message.contains("set color to a node property")), "{alone:?}");
        let misplaced = validate_err(&source.replace("\"graph\"", "\"table\""));
        assert!(misplaced.iter().any(|d| d.message.contains("colors is for graph plots")), "{misplaced:?}");
        let scale = validate_err(&source.replace("  size   = requests\n", "  size   = requests\n  size_scale = \"log\"\n"));
        assert!(scale.iter().any(|d| d.message.contains("it takes no size_scale")), "{scale:?}");
    }

    #[test]
    fn a_timeline_takes_a_time_lanes_a_caption_and_a_tooltip() {
        let source = r#"
query "steps" { cypher = "MATCH (s:Step) RETURN s.at AS at, s.actor AS actor, s.what AS what, s.amount AS amount" }
plot "flow" {
  type    = "timeline"
  query   = query.steps
  x       = at
  series  = actor
  caption = what
  tooltip = [amount]
}
"#;
        let spec = validate_ok(source);
        let plot = &spec.plots[0];
        assert_eq!((plot.x.as_str(), plot.series.as_deref(), plot.caption.as_deref()), ("at", Some("actor"), Some("what")));
        assert_eq!(plot.tooltip.as_deref(), Some(&["amount".to_string()][..]));
        let no_x = validate_err(&source.replace("  x       = at\n", ""));
        assert!(no_x.iter().any(|d| d.message.contains("requires x")), "{no_x:?}");
        let y = validate_err(&source.replace("  x       = at\n", "  x       = at\n  y       = amount\n"));
        assert!(y.iter().any(|d| d.message.contains("A timeline places events")), "{y:?}");
    }

    #[test]
    fn a_dashboard_block_sets_the_time_zone() {
        let source = r#"
dashboard "Operations" { timezone = "Asia/Hong_Kong" }
query "q" { cypher = "MATCH (n) RETURN n.at AS at" }
plot "t" {
  type  = "table"
  query = query.q
}
"#;
        assert_eq!(validate_ok(source).timezone.as_deref(), Some("Asia/Hong_Kong"));
        let unknown = validate_err(&source.replace("Asia/Hong_Kong", "HKT"));
        assert!(unknown.iter().any(|d| d.message.contains("Unknown timezone \"HKT\"")), "{unknown:?}");
        let twice = validate_err(&format!("{source}\ndashboard \"again\" {{ timezone = \"UTC\" }}"));
        assert!(twice.iter().any(|d| d.message.contains("one dashboard block")), "{twice:?}");
    }

    #[test]
    fn a_graph_chooses_its_labels_and_highlight() {
        let source = r#"
query "people" { cypher = "MATCH (a:Person)-[r:KNOWS]->(b:Person) RETURN a, r, b" }
plot "web" {
  type      = "graph"
  query     = query.people
  labels    = "all"
  highlight = "none"
}
"#;
        let spec = validate_ok(source);
        assert_eq!(spec.plots[0].labels.as_deref(), Some("all"));
        assert_eq!(spec.plots[0].highlight.as_deref(), Some("none"));
        let wrong = validate_err(&source.replace("\"all\"", "\"most\""));
        assert!(wrong.iter().any(|d| d.message.contains("Unknown labels: \"most\"; one of auto, all, focus, none")), "{wrong:?}");
        let misplaced = validate_err(&source.replace("\"graph\"", "\"table\""));
        assert!(misplaced.iter().any(|d| d.message.contains("labels is for graph plots")), "{misplaced:?}");
    }

    #[test]
    fn a_good_spec_validates() {
        let spec = validate_ok(GOOD);
        assert_eq!(spec.queries.len(), 1);
        assert_eq!(spec.plots.len(), 2);
        assert_eq!(spec.plots[0].kind, "line");
        assert_eq!(spec.plots[0].query, "latency");
        assert_eq!(spec.plots[1].y, None, "a table needs no y");

        // Blocks carry their kind keyword's position and their name's span.
        let query = &spec.queries[0];
        assert_eq!((query.line, query.col), (2, 1));
        assert_eq!(&GOOD[query.span.0..query.span.1], "query");
        assert_eq!(&GOOD[query.name_span.0..query.name_span.1], "\"latency\"");
        let raw = &spec.plots[1];
        assert_eq!(&GOOD[raw.span.0..raw.span.1], "plot");
        assert_eq!(&GOOD[raw.name_span.0..raw.name_span.1], "\"raw\"");
    }

    #[test]
    fn every_mistake_is_said_in_one_pass() {
        let source = r#"
query "a" { sql = "SELECT 1" }
query "a" { sql = "SELECT 2" }
plot "p" {
  type  = "donut"
  query = query.missing
  x     = timestamp
}
plot "q" {
  type  = "line"
  query = query.a
}
wat "huh" {}
"#;
        let diagnostics = validate_err(source);
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.contains("Duplicate query")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("\"donut\"")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("does not define")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("requires x")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("requires y")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("Unknown block")),
            "{messages:?}"
        );

        // Each diagnostic points: attribute mistakes at the attribute's name,
        // block mistakes at the kind keyword.
        let duplicate = diagnostics
            .iter()
            .find(|d| d.message.contains("Duplicate query"))
            .unwrap();
        assert_eq!((duplicate.line, duplicate.col), (3, 1));
        assert_eq!(&source[duplicate.span.0..duplicate.span.1], "query");

        let pie = diagnostics
            .iter()
            .find(|d| d.message.contains("\"donut\""))
            .unwrap();
        assert_eq!((pie.line, pie.col), (5, 3));
        assert_eq!(&source[pie.span.0..pie.span.1], "type");

        let missing = diagnostics
            .iter()
            .find(|d| d.message.contains("does not define"))
            .unwrap();
        assert_eq!((missing.line, missing.col), (6, 3));
        assert_eq!(&source[missing.span.0..missing.span.1], "query");

        let unknown = diagnostics
            .iter()
            .find(|d| d.message.contains("Unknown block"))
            .unwrap();
        assert_eq!((unknown.line, unknown.col), (13, 1));
        assert_eq!(&source[unknown.span.0..unknown.span.1], "wat");
    }

    #[test]
    fn diagnostics_carry_columns_and_spans_with_heredocs() {
        let source = r#"
query "q" {
  sql = <<SQL
    SELECT 1
  SQL
  bogus = 1
}
plot "p" { type = "line" query = query.q x = timestamp }
"#;
        let diagnostics = validate_err(source);
        // The unknown attribute below the heredoc points at its own name.
        let bogus = diagnostics
            .iter()
            .find(|d| d.message.contains("unknown attribute: bogus"))
            .unwrap();
        assert_eq!((bogus.line, bogus.col), (6, 3));
        assert_eq!(&source[bogus.span.0..bogus.span.1], "bogus");
        // A whole-block complaint points at the kind keyword.
        let requires_y = diagnostics
            .iter()
            .find(|d| d.message.contains("requires y"))
            .unwrap();
        assert_eq!((requires_y.line, requires_y.col), (8, 1));
        assert_eq!(&source[requires_y.span.0..requires_y.span.1], "plot");
    }

    #[test]
    fn locate_finds_blocks_attrs_and_refs() {
        // GOOD's layout, 1-based: the query block spans lines 2-7 (heredoc
        // included), plot "latency" lines 9-16, plot "raw" lines 18-22.
        let spec = validate_ok(GOOD);

        // On `latency` of `query  = query.latency` (line 11): the second
        // segment of the reference in plot "latency"'s query attribute.
        let Some(Hit::Ref {
            block,
            attr,
            segments,
            segment,
            span,
        }) = spec.locate(11, 20)
        else {
            panic!("a reference segment: {:?}", spec.locate(11, 20));
        };
        assert_eq!(
            (block.as_str(), attr.as_str(), segment),
            ("latency", "query", 1)
        );
        assert_eq!(segments, ["query", "latency"]);
        assert_eq!(&GOOD[span.0..span.1], "latency");

        // On the first segment, and on a bare single-segment reference.
        assert!(matches!(
            spec.locate(11, 14),
            Some(Hit::Ref { segment: 0, .. })
        ));
        assert!(matches!(
            spec.locate(12, 15),
            Some(Hit::Ref {
                attr,
                segment: 0,
                ..
            }) if attr == "x"
        ));

        // On an attribute name.
        assert_eq!(
            spec.locate(14, 4),
            Some(Hit::Attr {
                block: "latency".into(),
                name: "series".into(),
            })
        );

        // Inside the query's heredoc, and on the block header: the block.
        assert_eq!(
            spec.locate(4, 10),
            Some(Hit::Block {
                kind: "query".into(),
                name: "latency".into(),
                name_span: spec.queries[0].name_span,
            })
        );
        assert!(matches!(spec.locate(2, 3), Some(Hit::Block { .. })));

        // Between blocks and past the last one: nothing.
        assert_eq!(spec.locate(8, 1), None);
        assert_eq!(spec.locate(23, 1), None);
    }

    #[test]
    fn columns_check_against_a_live_query() {
        let spec = validate_ok(GOOD);
        let columns = |_: &str| -> Result<Vec<(String, String)>, String> {
            Ok(vec![
                ("timestamp".into(), "TIMESTAMP".into()),
                ("service".into(), "VARCHAR".into()),
                ("latency".into(), "DOUBLE".into()),
            ])
        };
        assert!(check_columns(&spec, &columns).is_empty());

        let bad = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "p" { type = "bar" query = query.q x = nope y = service }
"#,
        );
        let diagnostics = check_columns(&bad, &columns);
        assert!(
            diagnostics.iter().any(|d| d.message.contains("\"nope\"")),
            "{diagnostics:?}"
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("not numeric")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn quoted_column_names_work_where_identifiers_cannot() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "p" { type = "line" query = query.q x = "Order Date" y = revenue }
"#,
        );
        assert_eq!(spec.plots[0].x, "Order Date");
    }

    #[test]
    fn pies_and_maps_validate() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "share" { type = "pie" query = query.q x = channel y = total }
plot "where" {
  type  = "map"
  query = query.q
  lat   = geo_lat
  lng   = geo_lng
  color = type
}
plot "guessed" { type = "map" query = query.q }
"#,
        );
        assert_eq!(spec.plots[0].kind, "pie");
        let map = &spec.plots[1];
        assert_eq!(map.lat.as_deref(), Some("geo_lat"));
        assert_eq!(map.lng.as_deref(), Some("geo_lng"));
        assert_eq!(map.color.as_deref(), Some("type"));
        // A map needs neither x nor y, and may leave its coordinates to the
        // column names.
        assert_eq!(spec.plots[2].lat, None);
    }

    #[test]
    fn attributes_a_type_has_no_use_for_are_mistakes() {
        let diagnostics = validate_err(
            r#"
query "q" { sql = "SELECT 1" }
plot "a" { type = "map" query = query.q x = lng y = lat }
plot "b" { type = "line" query = query.q x = t y = v lat = geo_lat }
plot "c" { type = "pie" query = query.q x = t y = v series = s }
"#,
        );
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert!(
            messages.iter().any(|m| m.contains("takes no x")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("takes no y")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("lat is for map plots")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("takes no series")),
            "{messages:?}"
        );
        // Each points at the attribute, on its own line.
        let lat = diagnostics
            .iter()
            .find(|d| d.message.contains("lat is for map plots"))
            .unwrap();
        assert_eq!(lat.line, 4);
    }

    #[test]
    fn a_map_checks_its_coordinates_against_the_query() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "named" { type = "map" query = query.q lat = geo_lat lng = code }
plot "guessed" { type = "map" query = query.q }
"#,
        );
        let stations = |_: &str| -> Result<Vec<(String, String)>, String> {
            Ok(vec![
                ("code".into(), "VARCHAR".into()),
                ("geo_lat".into(), "DOUBLE".into()),
                ("geo_lng".into(), "DOUBLE".into()),
            ])
        };
        let diagnostics = check_columns(&spec, &stations);
        // A text longitude places nothing; the guessed map finds both.
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("lng = \"code\""),
            "{diagnostics:?}"
        );

        let no_coordinates = |_: &str| -> Result<Vec<(String, String)>, String> {
            Ok(vec![("code".into(), "VARCHAR".into())])
        };
        let diagnostics = check_columns(&spec, &no_coordinates);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("names no lat") && d.message.contains("guessed")),
            "{diagnostics:?}"
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("\"geo_lat\"")),
            "a named column the query lacks is reported: {diagnostics:?}"
        );
    }

    #[test]
    fn a_map_takes_a_size_its_scale_and_tooltip_columns() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "m" {
  type = "map"
  query = query.q
  size = requests
  size_scale = "log"
  tooltip = [place, requests, "Unique IPs"]
}
"#,
        );
        let map = &spec.plots[0];
        assert_eq!(map.size.as_deref(), Some("requests"));
        assert_eq!(map.size_scale.as_deref(), Some("log"));
        assert_eq!(
            map.tooltip.as_deref(),
            Some(&["place".to_string(), "requests".into(), "Unique IPs".into()][..])
        );
    }

    #[test]
    fn size_tooltip_and_their_scale_are_checked() {
        let diagnostics = validate_err(
            r#"
query "q" { sql = "SELECT 1" }
plot "a" { type = "map" query = query.q size = n size_scale = "cubic" }
plot "b" { type = "map" query = query.q size_scale = "log" }
plot "c" { type = "map" query = query.q tooltip = [] }
plot "d" { type = "map" query = query.q tooltip = place }
plot "e" { type = "bar" query = query.q x = t y = v size = n }
"#,
        );
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        let has = |needle: &str| messages.iter().any(|m| m.contains(needle));
        assert!(has("Unknown size_scale: \"cubic\""), "{messages:?}");
        assert!(has("set size to a numeric column too"), "{messages:?}");
        assert!(has("lists at least one column"), "{messages:?}");
        assert!(has("tooltip is a list of columns"), "{messages:?}");
        assert!(has("size is for map plots"), "{messages:?}");
    }

    #[test]
    fn size_and_tooltip_columns_must_exist_and_size_must_be_a_number() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 1" }
plot "m" {
  type = "map"
  query = query.q
  lat = lat
  lng = lng
  size = place
  tooltip = [place, nope]
}
"#,
        );
        let columns = |_: &str| {
            Ok(vec![
                ("lat".to_string(), "DOUBLE".to_string()),
                ("lng".to_string(), "DOUBLE".to_string()),
                ("place".to_string(), "VARCHAR".to_string()),
            ])
        };
        let diagnostics = check_columns(&spec, &columns);
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("size = \"place\" (VARCHAR), which is not numeric")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("tooltip = \"nope\"")),
            "{messages:?}"
        );
    }

    #[test]
    fn cards_and_widths_validate() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT count(*) AS n FROM orders" }
plot "n" { type = "card" query = query.q value = n title = "Orders" }
plot "first" { type = "card" query = query.q }
plot "half" { type = "bar" query = query.q x = n y = n width = 6 }
"#,
        );
        assert_eq!(spec.plots[0].value.as_deref(), Some("n"));
        assert_eq!(spec.plots[1].value, None, "a card may leave its column out");
        let widths: Vec<u8> = spec.plots.iter().map(Plot::width).collect();
        assert_eq!(widths, [3, 3, 6]);
    }

    #[test]
    fn cards_take_a_note_and_a_tone_and_text_panels_take_no_query() {
        let spec = validate_ok(
            r#"
query "q" { sql = "SELECT 2999 AS n, 'Sat, Jul 11' AS day" }
plot "head" {
  type  = "text"
  title = "System overview"
  text  = "24 stations, Oct 2025 to Sep 2026"
}
plot "busiest" { type = "card" query = query.q value = n note = day }
plot "trips" { type = "card" query = query.q note = "All riders" tone = "warning" }
plot "line" { type = "text" text = <<T
  A heading needs no title.
T
}
"#,
        );
        assert_eq!(spec.plots[0].kind, "text");
        assert_eq!(spec.plots[0].query, "", "a text panel draws no query");
        assert_eq!(spec.plots[0].width(), 12);
        assert_eq!(spec.plots[1].note, Some(Note::Column("day".into())));
        assert_eq!(spec.plots[2].note, Some(Note::Text("All riders".into())));
        assert_eq!(spec.plots[2].tone.as_deref(), Some("warning"));
        assert!(spec.plots[3].title.is_none());
    }

    #[test]
    fn note_tone_and_text_mistakes_are_said() {
        let diagnostics = validate_err(
            r#"
query "q" { sql = "SELECT 1 AS n" }
plot "a" { type = "card" query = query.q tone = "red" }
plot "b" { type = "line" query = query.q x = n y = n note = "x" tone = "good" }
plot "c" { type = "text" query = query.q title = "T" }
plot "d" { type = "text" }
plot "e" { type = "bar" query = query.q x = n y = n text = "words" }
"#,
        );
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        let has = |needle: &str| messages.iter().any(|m| m.contains(needle));
        assert!(has("Unknown tone: \"red\""), "{messages:?}");
        assert!(has("note is for card plots"), "{messages:?}");
        assert!(has("tone is for card plots"), "{messages:?}");
        assert!(
            has("A text panel holds a title and text, and draws no query; it takes no query"),
            "{messages:?}"
        );
        assert!(has("text panel \"d\" shows nothing"), "{messages:?}");
        assert!(has("text is for text panels"), "{messages:?}");
    }

    #[test]
    fn source_card_and_width_mistakes_are_said() {
        let diagnostics = validate_err(
            r#"
source "orders" { path = "o.csv" }
query "q" { sql = "SELECT 1" }
plot "a" { type = "card" query = query.q y = n series = s }
plot "b" { type = "line" query = query.q x = t y = v value = v }
plot "c" { type = "line" query = query.q x = t y = v width = 0 }
plot "d" { type = "line" query = query.q x = t y = v width = "6" }
"#,
        );
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        let has = |needle: &str| messages.iter().any(|m| m.contains(needle));
        assert!(has("a KhonsuGraph dashboard reads the open graph"), "{messages:?}");
        assert!(has("A card shows one value; it takes no y"), "{messages:?}");
        assert!(
            has("A card shows one value; it takes no series"),
            "{messages:?}"
        );
        assert!(has("value is for card plots"), "{messages:?}");
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.starts_with("width is"))
                .count(),
            2,
            "{messages:?}"
        );
        // A card needs no x or y.
        assert!(!has("requires x") && !has("requires y"), "{messages:?}");
    }

    #[test]
    fn graph_plot_size_is_not_checked_as_map_column() {
        let spec = validate_ok(
            r#"
query "g" { cypher = "MATCH (score:Node) RETURN score" }
plot "net" {
  type  = "graph"
  query = query.g
  size  = score
}
"#,
        );
        let diagnostics = check_columns(&spec, &|_| Ok(vec![("score".into(), "node".into())]));
        assert!(
            diagnostics.is_empty(),
            "graph node property size should never be reported as a map column: {diagnostics:?}"
        );
    }
}
