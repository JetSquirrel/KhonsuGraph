//! What a `.page` file means: a page is JSON that says which queries to run and
//! how to lay out blocks that show them. No code runs from it.
//!
//! ```json
//! {
//!   "format": "khonsu-page", "version": 1,
//!   "title": "Blast radius",
//!   "queries": { "services": { "cypher": "MATCH (s:Service) RETURN s.name AS service" } },
//!   "filters": { "service": { "on": "services", "column": "service", "match": "s.name" } },
//!   "root": { "type": "row", "children": [
//!     { "type": "table", "query": "services", "size": { "px": 320 } },
//!     { "type": "text", "text": ["Pick a service", "to see what it calls."] }
//!   ] }
//! }
//! ```
//!
//! * `row`, `column` and `stack` hold `children`; a stack shows one at a time,
//!   behind tabs. Everything else is a block, named by its `id` (by default its
//!   query's name, or its type).
//! * `size` is `{"px": n}`, or `{"weight": n}`, a share of what is left.
//! * a page, and each query, may say what it is for in `about`.
//! * a `query` holds one statement, `cypher` or `sql`, that only reads. Text of
//!   any kind may be a list of lines.
//! * JSON has no comments: a page and a query say what they are for in `about`.
//! * a `filter` picks a value on a `table`'s row or a `graph`'s node, for the
//!   queries that read `$name` (see `filter.rs`).
//! * `findings` shows an investigation report, the file `report` names beside
//!   the page.
//!
//! Everything here is checked without a graph. Whether a query returns the
//! column a block names is `check.rs`'s half.

use std::collections::HashSet;

use khonsu_core::Language;
use serde::Serialize;

use super::syntax::{self, At, Member, Node, SyntaxError, Value};

pub const FORMAT: &str = "khonsu-page";
pub const VERSION: u32 = 1;

/// What holds other parts of the page.
pub const CONTAINERS: &[&str] = &["row", "column", "stack"];
/// What shows something.
pub const BLOCKS: &[&str] = &["graph", "table", "card", "text", "findings", "steps"];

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

/// The blocks a filter can pick a value on: a table by its row, a graph by its node.
pub const FILTER_BLOCKS: &[&str] = &["table", "graph"];

/// Words that make a statement write. This is a diagnostic, not a guard:
/// page queries run in a read transaction (`Graph::run_read`), where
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
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub title: Option<String>,
    /// The zone times are shown in, as written and known to parse.
    pub timezone: Option<String>,
    /// The investigation report `findings` blocks show, as written: a path
    /// from the page's own folder.
    pub report: Option<String>,
    pub report_at: At,
    pub queries: Vec<Query>,
    /// Every block, in the order the page reads.
    pub blocks: Vec<Block>,
    pub filters: Vec<Filter>,
    pub root: Option<Layout>,
}

#[derive(Debug, Clone)]
pub struct Query {
    pub name: String,
    /// The statement: Cypher or PostgreSQL SQL, as `language` says. Empty only
    /// while the page has diagnostics.
    pub text: String,
    pub language: Language,
    pub at: At,
}

/// One part of the page: a container and what it holds, or a block by its id.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    /// `row`, `column`, `stack` or `block`.
    pub kind: &'static str,
    /// Unique on the page and the same on every read of the same layout.
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    /// What a stack calls it on its tab.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Layout>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Px(f64),
    /// A share of the space the fixed parts leave.
    Weight(f64),
}

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub name: String,
    pub kind: String,
    /// The query it shows; empty for a block that runs none.
    pub query: String,
    pub title: Option<String>,
    /// The column a `card` shows; `None` shows the first.
    pub value: Option<String>,
    /// The line under a `card`'s value.
    pub note: Option<Note>,
    /// A `card`'s colour, one of [`TONES`]; `None` is plain ink.
    pub tone: Option<String>,
    /// A `text` block's Markdown.
    pub text: Option<String>,
    /// The node property a `graph` shows under each node; `None` picks a
    /// name-like one.
    pub caption: Option<String>,
    /// The node property a `graph` groups nodes by; `None` draws no groups.
    pub group: Option<String>,
    /// One of [`LABELS`]; `None` is `auto`.
    pub labels: Option<String>,
    /// One of [`HIGHLIGHTS`]; `None` is `neighbors`.
    pub highlight: Option<String>,
    /// The node property whose values color a `graph`'s nodes, and the fixed
    /// colors of some: one of [`GRAPH_COLORS`] or `#rrggbb`.
    pub color: Option<String>,
    pub colors: Vec<(String, String)>,
    /// The numeric node property that sizes a `graph`'s nodes.
    pub size_by: Option<String>,
    /// The findings a `findings` block shows, by ID; empty shows every one.
    pub only: Vec<String>,
    /// What a `steps` block lists, in order.
    pub items: Vec<String>,
    pub at: At,
    pub end_line: usize,
}

/// A `card`'s note: words as written, or a column's value from the row the
/// card shows, so "Sat, Jul 11" can come from the same query as its number.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Text(String),
    Column(String),
}

/// A value a click on one block picks, for the queries that read `$name`.
#[derive(Debug, Clone)]
pub struct Filter {
    pub name: String,
    /// The block the value is picked on.
    pub block: String,
    /// The table's column or the graph's node property picked and compared.
    pub column: String,
    /// The Cypher expression a Cypher query compares the pick with, such as
    /// `h.name`. SQL queries compare `column` itself.
    pub match_expr: Option<String>,
    /// Each click adds its value to the pick or takes it out, and a query
    /// reads any of them: `$name` is `IN [...]`.
    pub multiple: bool,
    pub at: At,
}

impl Spec {
    /// The column each filter `query` reads compares, for its `$name` to
    /// stand for a predicate whether or not anything is picked.
    pub fn targets_of(&self, query: &Query) -> std::collections::HashMap<String, super::filter::Target> {
        self.filters_of(query)
            .into_iter()
            .map(|f| (f.name.clone(), super::filter::Target { column: f.column.clone() }))
            .collect()
    }

    /// The filters a query reads, in the order its text names them.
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

/// One thing wrong with the file, and where. Checking collects rather than
/// stops: a page being written has all its mistakes worth saying in one pass.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub at: At,
    pub message: String,
}

impl From<SyntaxError> for Diagnostic {
    fn from(error: SyntaxError) -> Self {
        Self { at: error.at, message: error.message }
    }
}

/// The page `source` says, or everything wrong with it.
pub fn read(source: &str) -> Result<Spec, Vec<Diagnostic>> {
    let (spec, diagnostics) = read_partial(source);
    if diagnostics.is_empty() {
        Ok(spec)
    } else {
        Err(diagnostics)
    }
}

/// The page as far as it goes, with what is wrong with it: `check` goes on to
/// run the sound queries, so one run lists every mistake rather than one stage
/// of them at a time. Text that is not JSON gives an empty page and one mistake.
pub fn read_partial(source: &str) -> (Spec, Vec<Diagnostic>) {
    let mut reader = Reader::default();
    match syntax::parse(source) {
        Ok(node) => reader.page(&node),
        Err(error) => reader.diagnostics.push(error.into()),
    }
    reader.diagnostics.sort_by_key(|d| d.at.span.0);
    (reader.spec, reader.diagnostics)
}

fn listed(names: &[&str]) -> String {
    names.join(", ")
}

#[derive(Default)]
struct Reader {
    spec: Spec,
    diagnostics: Vec<Diagnostic>,
}

impl Reader {
    fn say(&mut self, at: At, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic { at, message: message.into() });
    }

    fn object<'a>(&mut self, node: &'a Node, what: &str) -> &'a [Member] {
        match &node.value {
            Value::Object(members) => members,
            _ => {
                self.say(node.at, format!("{what} is an object: {{ … }}"));
                &[]
            }
        }
    }

    fn string(&mut self, member: &Member) -> Option<String> {
        match &member.value.value {
            Value::Str(text) if !text.trim().is_empty() => Some(text.clone()),
            Value::Str(_) => {
                self.say(member.value.at, format!("{} is empty", member.key));
                None
            }
            _ => {
                self.say(member.value.at, format!("{} is a string", member.key));
                None
            }
        }
    }

    /// Longer text: a string, or its lines in a list.
    fn lines(&mut self, member: &Member) -> Option<String> {
        match &member.value.value {
            Value::Str(_) => self.string(member),
            Value::List(_) => {
                let text = self.strings(member)?.join("\n");
                if text.trim().is_empty() {
                    self.say(member.value.at, format!("{} is empty", member.key));
                    return None;
                }
                Some(text)
            }
            _ => {
                self.say(member.value.at, format!("{} is a string, or a list of its lines", member.key));
                None
            }
        }
    }

    fn strings(&mut self, member: &Member) -> Option<Vec<String>> {
        let Value::List(items) = &member.value.value else {
            self.say(member.value.at, format!("{} is a list of strings", member.key));
            return None;
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            match &item.value {
                Value::Str(text) => out.push(text.clone()),
                _ => {
                    self.say(item.at, format!("{} lists strings", member.key));
                    return None;
                }
            }
        }
        Some(out)
    }

    fn one_of(&mut self, member: &Member, allowed: &[&str]) -> Option<String> {
        let word = self.string(member)?;
        if allowed.contains(&word.as_str()) {
            return Some(word);
        }
        self.say(member.value.at, format!("Unknown {}: {word:?}; one of {}", member.key, listed(allowed)));
        None
    }

    fn page(&mut self, node: &Node) {
        let members = self.object(node, "A page");
        if members.is_empty() {
            if self.diagnostics.is_empty() {
                self.say(node.at, "A page holds format, version and root");
            }
            return;
        }
        for (key, wanted) in [("format", Value::Str(FORMAT.into())), ("version", Value::Number(VERSION.into()))] {
            let shown = if key == "format" { format!("{FORMAT:?}") } else { VERSION.to_string() };
            match members.iter().find(|m| m.key == key) {
                Some(member) if member.value.value == wanted => {}
                Some(member) if key == "version" && matches!(member.value.value, Value::Number(n) if n > f64::from(VERSION)) => {
                    self.say(member.value.at, "This page was written for a later KhonsuGraph; update to read it");
                }
                Some(member) => self.say(member.value.at, format!("{key} is {shown}")),
                None => self.say(node.at, format!("A page starts with \"{key}\": {shown}")),
            }
        }
        let mut root = None;
        for member in members {
            match member.key.as_str() {
                "format" | "version" => {}
                "title" => self.spec.title = self.string(member),
                // For whoever reads the file: JSON has no comments.
                "about" => {
                    self.lines(member);
                }
                "timezone" => {
                    if let Some(zone) = self.string(member) {
                        if crate::zone::Zone::parse(&zone).is_some() {
                            self.spec.timezone = Some(zone);
                        } else {
                            self.say(member.value.at, format!("Unknown timezone {zone:?}: an IANA name (\"Asia/Hong_Kong\"), \"UTC\", \"local\" or an offset (\"+08:00\")"));
                        }
                    }
                }
                "report" => {
                    self.spec.report = self.string(member);
                    self.spec.report_at = member.value.at;
                }
                "queries" => {
                    for query in self.object(&member.value, "queries") {
                        let query = self.query(query);
                        self.spec.queries.push(query);
                    }
                }
                "filters" => {
                    for filter in self.object(&member.value, "filters") {
                        let filter = self.filter(filter);
                        self.spec.filters.push(filter);
                    }
                }
                "root" => root = Some(&member.value),
                other => self.say(member.at, format!("Unknown key {other:?}; a page holds format, version, title, about, timezone, report, queries, filters and root")),
            }
        }
        match root {
            Some(root) => self.spec.root = self.part(root, "0".into(), false),
            None => self.say(node.at, "A page needs a root: the row, column or block that fills it"),
        }
        self.resolve(members);
    }

    fn query(&mut self, member: &Member) -> Query {
        let mut statement = None;
        let what = format!("query {:?}", member.key);
        let before = self.diagnostics.len();
        for part in self.object(&member.value, &what) {
            let language = match part.key.as_str() {
                "cypher" => Language::Cypher,
                "sql" => Language::Sql,
                "about" => {
                    self.lines(part);
                    continue;
                }
                other => {
                    self.say(part.at, format!("A query holds cypher or sql, and about; unknown key {other:?}"));
                    continue;
                }
            };
            if statement.is_some() {
                self.say(part.at, "A query holds one statement: cypher or sql, not both");
                continue;
            }
            let text = self.lines(part).unwrap_or_default();
            if let Some(word) = writing_keyword(language, &text) {
                self.say(part.at, format!("{what} writes ({word}); a page only reads the graph"));
            }
            statement = Some((language, text));
        }
        if statement.is_none() && self.diagnostics.len() == before {
            self.say(member.at, format!("{what} needs cypher or sql"));
        }
        // A flawed query still joins the page, with no text, so its mistake
        // does not come back from every block that shows it.
        let (language, text) = statement.unwrap_or((Language::Cypher, String::new()));
        Query { name: member.key.clone(), text, language, at: member.at }
    }

    fn filter(&mut self, member: &Member) -> Filter {
        let name = &member.key;
        // `$name` ends at the first character that is not a letter, digit or
        // underscore, so the name must be made of nothing else.
        let mut chars = name.chars();
        let identifier = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !identifier {
            self.say(member.at, format!("filter {name:?}: a query reads a filter as $name, so its name is letters, digits and _, not starting with a digit"));
        }
        let mut filter = Filter { name: name.clone(), block: String::new(), column: String::new(), match_expr: None, multiple: false, at: member.at };
        let parts = self.object(&member.value, &format!("filter {name:?}"));
        for part in parts {
            match part.key.as_str() {
                "on" => filter.block = self.string(part).unwrap_or_default(),
                "column" => filter.column = self.string(part).unwrap_or_default(),
                "match" => filter.match_expr = self.string(part).map(|text| text.trim().to_string()),
                "multiple" => match part.value.value {
                    Value::Bool(value) => filter.multiple = value,
                    _ => self.say(part.value.at, "multiple is true or false"),
                },
                other => self.say(part.at, format!("A filter holds on, column, match and multiple; unknown key {other:?}")),
            }
        }
        for (key, what) in [("on", "the id of the table or graph a value is picked on"), ("column", "the table's column, or the graph's node property, a click gives")] {
            if !parts.iter().any(|p| p.key == key) {
                self.say(member.at, format!("filter {name:?} needs {key}: {what}"));
            }
        }
        filter
    }

    fn size(&mut self, member: &Member) -> Option<Size> {
        if let Value::Object(parts) = &member.value.value {
            if let [part] = parts.as_slice() {
                match (part.key.as_str(), &part.value.value) {
                    ("px", Value::Number(n)) if *n > 0.0 => return Some(Size::Px(*n)),
                    ("weight", Value::Number(n)) if *n > 0.0 => return Some(Size::Weight(*n)),
                    _ => {}
                }
            }
        }
        self.say(member.value.at, "size is {\"px\": n} or {\"weight\": n}, n above 0");
        None
    }

    /// One part of the page and, for a container, what it holds. `None` when
    /// what it is cannot be told.
    fn part(&mut self, node: &Node, key: String, tabbed: bool) -> Option<Layout> {
        let members = self.object(node, "A part of the page");
        let Some(kind) = members.iter().find(|m| m.key == "type") else {
            if !members.is_empty() {
                self.say(node.at, format!("This needs a type: {}, or {}", listed(CONTAINERS), listed(BLOCKS)));
            }
            return None;
        };
        let word = self.string(kind)?;
        if let Some(container) = CONTAINERS.iter().find(|c| **c == word) {
            return Some(self.container(container, node, members, key));
        }
        if !BLOCKS.contains(&word.as_str()) {
            self.say(kind.value.at, format!("Unknown type: {word:?}; one of {}, {}", listed(CONTAINERS), listed(BLOCKS)));
            return None;
        }
        let (block, size) = self.block(&word, node, members);
        let layout = Layout {
            kind: "block",
            key,
            title: tabbed.then(|| block.title.clone().unwrap_or_else(|| block.name.clone())),
            block: Some(block.name.clone()),
            size,
            children: Vec::new(),
        };
        self.spec.blocks.push(block);
        Some(layout)
    }

    fn container(&mut self, kind: &'static str, node: &Node, members: &[Member], key: String) -> Layout {
        let mut layout = Layout { kind, key, block: None, title: None, size: None, children: Vec::new() };
        let mut held = None;
        for member in members {
            match member.key.as_str() {
                "type" => {}
                "title" => layout.title = self.string(member),
                "size" => layout.size = self.size(member),
                "children" => match &member.value.value {
                    Value::List(children) => held = Some(children),
                    _ => {
                        self.say(member.value.at, "children is a list");
                        held = Some(const { &Vec::new() });
                    }
                },
                other => self.say(member.at, format!("A {kind} holds children, size and title; unknown key {other:?}")),
            }
        }
        match held {
            None => self.say(node.at, format!("A {kind} needs children")),
            Some(children) => {
                for (ix, child) in children.iter().enumerate() {
                    let part = self.part(child, format!("{}.{ix}", layout.key), kind == "stack");
                    layout.children.extend(part);
                }
            }
        }
        if kind == "stack" {
            for (ix, child) in layout.children.iter_mut().enumerate() {
                child.title.get_or_insert_with(|| (ix + 1).to_string());
            }
        }
        layout
    }

    fn block(&mut self, kind: &str, node: &Node, members: &[Member]) -> (Block, Option<Size>) {
        let own: &[&str] = match kind {
            "graph" => &["query", "caption", "group", "labels", "highlight", "color", "colors", "sizeBy"],
            "table" => &["query"],
            "card" => &["query", "value", "note", "tone"],
            "text" => &["text"],
            "findings" => &["only"],
            _ => &["items"],
        };
        let mut block = Block { kind: kind.to_string(), at: node.at, end_line: node.end_line, ..Block::default() };
        let mut size = None;
        for member in members {
            let key = member.key.as_str();
            match key {
                "type" => {}
                "id" => block.name = self.string(member).unwrap_or_default(),
                "title" => block.title = self.string(member),
                "size" => size = self.size(member),
                _ if !own.contains(&key) => self.say(member.at, format!("A {kind} holds id, title, size, {}; unknown key {key:?}", listed(own))),
                "query" => block.query = self.string(member).unwrap_or_default(),
                "value" => block.value = self.string(member),
                "note" => block.note = self.note(member),
                "tone" => block.tone = self.one_of(member, TONES),
                "text" => block.text = self.lines(member),
                "caption" => block.caption = self.string(member),
                "group" => block.group = self.string(member),
                "labels" => block.labels = self.one_of(member, LABELS),
                "highlight" => block.highlight = self.one_of(member, HIGHLIGHTS),
                "color" => block.color = self.string(member),
                "colors" => block.colors = self.colors(member),
                "sizeBy" => block.size_by = self.string(member),
                "only" => block.only = self.strings(member).unwrap_or_default(),
                _ => block.items = self.strings(member).unwrap_or_default(),
            }
        }
        let has = |key: &str| members.iter().any(|m| m.key == key);
        if own.contains(&"query") && !has("query") {
            self.say(node.at, format!("A {kind} needs query: the name of one of the page's queries"));
        }
        if kind == "text" && !has("text") && !has("title") {
            self.say(node.at, "A text block shows nothing: give it a title, text, or both");
        }
        if kind == "steps" && !has("items") {
            self.say(node.at, "A steps block needs items: what to do next, first thing first");
        }
        if !block.colors.is_empty() && block.color.is_none() {
            self.say(node.at, "colors fixes the color of values of color; set color to a node property too");
        }
        if block.name.is_empty() {
            block.name = if block.query.is_empty() { kind.to_string() } else { block.query.clone() };
        }
        if self.spec.blocks.iter().any(|b| b.name == block.name) {
            self.say(node.at, format!("Two blocks are called {:?}; give this one an id of its own", block.name));
        }
        (block, size)
    }

    fn note(&mut self, member: &Member) -> Option<Note> {
        if let Value::Object(parts) = &member.value.value {
            if let [part] = parts.as_slice() {
                if part.key == "column" {
                    return self.string(part).map(Note::Column);
                }
            }
            self.say(member.value.at, "note is words, or {\"column\": \"name\"} for a column's value");
            return None;
        }
        self.string(member).map(Note::Text)
    }

    fn colors(&mut self, member: &Member) -> Vec<(String, String)> {
        let mut colors = Vec::new();
        for part in self.object(&member.value, "colors") {
            let Some(color) = self.string(part) else { continue };
            if is_graph_color(&color) {
                colors.push((part.key.clone(), color));
            } else {
                self.say(part.value.at, format!("Unknown color {color:?}; one of {} or #rrggbb", listed(GRAPH_COLORS)));
            }
        }
        colors
    }

    /// What names something else on the page: it has to be there.
    fn resolve(&mut self, members: &[Member]) {
        let mut found = Vec::new();
        let names: HashSet<&str> = self.spec.queries.iter().map(|q| q.name.as_str()).collect();
        for block in &self.spec.blocks {
            if !block.query.is_empty() && !names.contains(block.query.as_str()) {
                found.push((block.at, format!("{} {:?} shows query {:?}, which the page does not have", block.kind, block.name, block.query)));
            }
            if block.kind == "findings" && self.spec.report.is_none() && !members.iter().any(|m| m.key == "report") {
                found.push((block.at, "A findings block shows an investigation report: name its file in the page's report".into()));
            }
        }
        for filter in self.spec.filters.iter().filter(|f| !f.block.is_empty()) {
            match self.spec.blocks.iter().find(|b| b.name == filter.block) {
                None => found.push((filter.at, format!("filter {:?} picks on {:?}, but no block has that id", filter.name, filter.block))),
                Some(block) if !FILTER_BLOCKS.contains(&block.kind.as_str()) => found.push((
                    filter.at,
                    format!("filter {:?} picks on {:?}, a {}; a value is picked on a {}", filter.name, block.name, block.kind, FILTER_BLOCKS.join(" or a ")),
                )),
                Some(_) => {}
            }
        }
        for query in &self.spec.queries {
            for problem in super::filter::placement_problems(&query.text, query.language) {
                found.push((query.at, format!("query {:?}: {problem}", query.name)));
            }
            for placeholder in super::filter::placeholders_in(&query.text, query.language) {
                match self.spec.filters.iter().find(|f| f.name == placeholder.name) {
                    None => found.push((query.at, format!("query {:?} reads ${}, but the page has no filter of that name", query.name, placeholder.name))),
                    Some(filter) if query.language == Language::Cypher && filter.match_expr.is_none() => found.push((
                        query.at,
                        format!("Cypher query {:?} reads ${}: give the filter the expression to compare, \"match\": \"n.{}\"", query.name, filter.name, filter.column),
                    )),
                    Some(_) => {}
                }
            }
        }
        for (at, message) in found {
            self.say(at, message);
        }
    }
}

/// One of [`GRAPH_COLORS`], or `#rrggbb`.
pub fn is_graph_color(color: &str) -> bool {
    GRAPH_COLORS.contains(&color) || color.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A query's result columns, by the query's name; `None` when it did not run.
pub type ColumnLookup<'a> = dyn Fn(&str) -> Option<Vec<String>> + 'a;

/// The columns blocks and filters name, against what their queries return:
/// the half of checking that needs a graph.
pub fn check_columns(spec: &Spec, columns: &ColumnLookup) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut want = |at: At, who: String, query: &str, column: &str| {
        let Some(available) = columns(query) else { return };
        if !available.iter().any(|name| name.eq_ignore_ascii_case(column)) {
            diagnostics.push(Diagnostic { at, message: format!("{who} names column {column:?}, which query {query:?} does not return; it returns: {}", available.join(", ")) });
        }
    };
    for filter in &spec.filters {
        // A graph's filter picks a node property, not a result column.
        if let Some(block) = spec.blocks.iter().find(|b| b.name == filter.block && b.kind == "table") {
            want(filter.at, format!("filter {:?}", filter.name), &block.query, &filter.column);
        }
    }
    for block in spec.blocks.iter().filter(|b| b.kind == "card") {
        let who = format!("card {:?}", block.name);
        if let Some(value) = &block.value {
            want(block.at, who.clone(), &block.query, value);
        }
        if let Some(Note::Column(column)) = &block.note {
            want(block.at, who, &block.query, column);
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(rest: &str) -> String {
        format!("{{\"format\": \"khonsu-page\", \"version\": 1,\n{rest}}}")
    }

    fn mistakes(rest: &str) -> Vec<String> {
        read_partial(&page(rest)).1.into_iter().map(|d| format!("{}: {}", d.at.line, d.message)).collect()
    }

    #[track_caller]
    fn one(rest: &str, words: &str) {
        let found = mistakes(rest);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains(words), "{found:?}");
    }

    const QUERIES: &str = r#""queries": {"q": {"cypher": "MATCH (n) RETURN n.name AS name"}},"#;

    #[test]
    fn a_page_is_a_tree_of_blocks() {
        let spec = read(&page(
            r##""title": "T", "about": ["for", "you"], "timezone": "UTC",
            "queries": {"q": {"cypher": ["MATCH (n)", "WHERE $f", "RETURN n"]}, "s": {"sql": "SELECT 1 AS one", "about": "one"}},
            "filters": {"f": {"on": "list", "column": "one", "match": "n.one", "multiple": true}},
            "root": {"type": "column", "children": [
              {"type": "text", "title": "Hi"},
              {"type": "row", "size": {"px": 300}, "children": [
                {"type": "table", "id": "list", "query": "s", "size": {"weight": 2}},
                {"type": "stack", "children": [
                  {"type": "graph", "query": "q", "title": "Map", "color": "kind", "colors": {"a": "good", "b": "#d03b3b"}, "sizeBy": "n"},
                  {"type": "column", "children": [{"type": "card", "query": "s", "note": {"column": "one"}}]}
                ]}
              ]},
              {"type": "steps", "items": ["one", "two"]}
            ]}"##,
        ))
        .unwrap();
        assert_eq!(spec.queries[0].text, "MATCH (n)\nWHERE $f\nRETURN n");
        assert_eq!(spec.blocks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["text", "list", "q", "s", "steps"], "an id, else the query, else the type");
        assert_eq!(spec.blocks[2].colors, [("a".to_string(), "good".to_string()), ("b".into(), "#d03b3b".into())]);
        assert_eq!(spec.blocks[3].note, Some(Note::Column("one".into())));
        assert!(spec.filters[0].multiple);
        let root = serde_json::to_value(spec.root.unwrap()).unwrap();
        assert_eq!(root["children"][1]["size"], serde_json::json!({"px": 300.0}));
        assert_eq!(root["children"][1]["children"][0], serde_json::json!({"kind": "block", "key": "0.1.0", "block": "list", "size": {"weight": 2.0}}));
        let tabs = &root["children"][1]["children"][1]["children"];
        assert_eq!((&tabs[0]["title"], &tabs[1]["title"]), (&"Map".into(), &"2".into()), "every tab is called something");
    }

    #[test]
    fn every_mistake_is_said_at_once_and_where() {
        let found = mistakes(
            r#""queries": {"w": {"cypher": "CREATE (n)"}},
            "root": {"type": "row", "children": [
              {"type": "table", "query": "gone"},
              {"type": "chart"},
              {"type": "card", "query": "w", "tone": "loud", "width": 3}
            ]}"#,
        );
        assert_eq!(found.len(), 5, "{found:#?}");
        assert!(found[0].starts_with("2: ") && found[0].contains("writes (CREATE)"), "{}", found[0]);
        assert!(found[1].starts_with("4: ") && found[1].contains("does not have"), "{}", found[1]);
        assert!(found[2].starts_with("5: ") && found[2].contains("one of row, column, stack, graph"), "{}", found[2]);
        assert!(found[3].contains("Unknown tone") && found[4].contains("unknown key \"width\""), "{found:#?}");
    }

    #[test]
    fn what_a_page_must_have() {
        assert!(read_partial("{}").1[0].message.contains("format, version and root"));
        assert!(read_partial("[]").1[0].message.contains("an object"));
        assert!(read_partial(r#"{"root": {"type": "text", "title": "x"}}"#).1.iter().any(|d| d.message.contains("\"format\": \"khonsu-page\"")));
        assert!(read_partial(r#"{"format": "khonsu-page", "version": 2, "root": {"type": "text", "title": "x"}}"#).1[0].message.contains("later KhonsuGraph"));
        one("\"title\": \"x\"", "needs a root");
        one(r#""root": {"type": "row"}"#, "needs children");
        one(r#""root": {"type": "text"}"#, "shows nothing");
        one(r#""root": {"type": "steps"}"#, "needs items");
        one(r#""root": {"type": "findings"}"#, "report");
        one(r#""root": {"title": "x"}"#, "needs a type");
        one(r#""root": {"type": "text", "title": "x", "size": 3}"#, "size is");
        one(r#""timezone": "Mars", "root": {"type": "text", "title": "x"}"#, "Unknown timezone");
        one(&format!(r#"{QUERIES} "root": {{"type": "row", "children": [{{"type": "table", "query": "q"}}, {{"type": "table", "query": "q"}}]}}"#), "id of its own");
        one(&format!(r#"{QUERIES} "root": {{"type": "graph", "query": "q", "colors": {{"a": "good"}}}}"#), "set color");
    }

    #[test]
    fn a_filter_names_a_block_that_can_be_picked_on() {
        let with = |filter: &str, block: &str| mistakes(&format!(r#""queries": {{"q": {{"cypher": "MATCH (n) RETURN n"}}, "r": {{"cypher": "MATCH (n) WHERE $f RETURN n"}}}}, "filters": {{{filter}}}, "root": {{"type": "row", "children": [{block}, {{"type": "table", "query": "r"}}]}}"#));
        let table = r#"{"type": "table", "query": "q"}"#;
        assert!(with(r#""f": {"on": "q", "column": "n", "match": "n.x"}"#, table).is_empty());
        assert!(with(r#""f": {"on": "zz", "column": "n", "match": "n.x"}"#, table)[0].contains("no block has that id"));
        assert!(with(r#""f": {"on": "q", "column": "n", "match": "n.x"}"#, r#"{"type": "card", "query": "q"}"#)[0].contains("picked on a table or a graph"));
        assert!(with(r#""f": {"on": "q", "column": "x"}"#, table)[0].contains("\"match\": \"n.x\""));
        assert!(with(r#""f": {"on": "q", "match": "n.x"}"#, table)[0].contains("needs column"));
        assert!(with("", table)[0].contains("no filter of that name"));
        assert!(with(r#""f": {"on": "q", "column": "n", "match": "n.x"}, "a b": {"on": "q", "column": "n"}"#, table)[0].contains("letters, digits"));
    }

    #[test]
    fn columns_are_checked_against_what_queries_return() {
        let spec = read(&page(&format!(r#"{QUERIES} "filters": {{"f": {{"on": "t", "column": "nope"}}}}, "root": {{"type": "row", "children": [{{"type": "table", "id": "t", "query": "q"}}, {{"type": "card", "query": "q", "value": "NAME", "note": {{"column": "gone"}}}}]}}"#))).unwrap();
        let found = check_columns(&spec, &|_| Some(vec!["name".into()]));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].message.contains("\"nope\"") && found[1].message.contains("\"gone\""));
        assert!(check_columns(&spec, &|_| None).is_empty(), "a query that did not run is its own mistake");
    }

    #[test]
    fn a_statement_that_writes_is_told_from_one_that_mentions_writing() {
        assert_eq!(writing_keyword(Language::Cypher, "MATCH (n) SET n.x = 1"), Some("SET".into()));
        assert_eq!(writing_keyword(Language::Cypher, "MATCH (n) WHERE n.set = 'DELETE' RETURN n // CREATE"), None);
        assert_eq!(writing_keyword(Language::Sql, "SELECT 'it''s' -- DROP\n, 1"), None);
        assert_eq!(writing_keyword(Language::Sql, "DROP TABLE t"), Some("DROP".into()));
    }
}
