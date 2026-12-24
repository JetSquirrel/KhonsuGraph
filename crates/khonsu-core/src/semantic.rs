//! Cypher in the ontology's words, and Cypher checked against a graph.
//!
//! **Rewriting.** In `khonsu query --semantic`, a label that names a concept
//! (`(d:Device)`) becomes every label the mappings give that concept or what
//! extends it, in this graph (`(d:Host:Server)`): HawDB reads `(:A:B)` as A
//! or B. A relationship type that names a relationship (`[:runs_on]`) becomes
//! the types mapped to it (`[:RAN_ON|EXEC_ON]`). Anything else is left as
//! written, so labels and types of the graph itself still work. A concept no
//! label in the graph holds is refused, since an empty answer would read as
//! "nothing found".
//!
//! **Checking.** [`validate`] reads the patterns of a statement and says, before
//! it runs, what the graph cannot match: a label or type it does not hold, a
//! `(label)-[type]->(label)` it holds only the other way round or not at all,
//! a variable-length pattern without an upper bound, and patterns in one MATCH
//! that share no variable (every pair of their rows is returned).
//!
//! Both read the text with a scanner, not a parser: they skip strings,
//! comments and map literals, and only look inside `(...)` and `[...]` that
//! are patterns. What they cannot read is left alone, never guessed at.

use crate::ontology::{Library, Status};
use crate::schema::GraphSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Above this relationship count, HawDB's `system.graph_statistics` may omit
/// some `(source_label, target_label)` patterns, so pattern mismatches are
/// downgraded from hard errors to warnings.
const LARGE_GRAPH_RELATIONSHIPS: u64 = 10_000;

/// A label or type in a statement, where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Name {
    text: String,
    start: usize,
    end: usize,
}

/// A node pattern: its variable and labels.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Node {
    variable: Option<String>,
    labels: Vec<Name>,
}

/// A relationship pattern between two nodes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Rel {
    variable: Option<String>,
    types: Vec<Name>,
    /// `->`: `Some(true)`, `<-`: `Some(false)`, either way: `None`.
    forward: Option<bool>,
    /// A `*` with no upper bound.
    unbounded: bool,
    /// A variable-length pattern that may traverse more than 1 hop (e.g. `*1..3`, `*2`).
    multi_hop: bool,
}

/// One chain of nodes and relationships, `(a)-[r]->(b)<-[s]-(c)`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Chain {
    nodes: Vec<Node>,
    rels: Vec<Rel>,
    /// Which MATCH clause it is in (counted from 0), and which comma-separated
    /// part of it; `None` outside a MATCH.
    clause: Option<(usize, usize)>,
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The end of a quoted string or name starting at `at`.
fn past_quote(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut i = at + 1;
    while i < bytes.len() && bytes[i] != quote {
        i += if bytes[i] == b'\\' && quote != b'`' { 2 } else { 1 };
    }
    (i + 1).min(bytes.len())
}

/// True when the `{` at `at` opens a Cypher subquery block (`CALL { ... }`,
/// `EXISTS { ... }`, `COUNT { ... }`, `COLLECT { ... }`) rather than a map literal.
fn is_subquery_brace(bytes: &[u8], at: usize) -> bool {
    let mut end = at;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if start == end {
        return false;
    }
    let word = String::from_utf8_lossy(&bytes[start..end]);
    word.eq_ignore_ascii_case("CALL")
        || word.eq_ignore_ascii_case("EXISTS")
        || word.eq_ignore_ascii_case("COUNT")
        || word.eq_ignore_ascii_case("COLLECT")
}

/// The statement with strings, comments and map literals blanked out to
/// spaces, byte for byte, so positions stay the same. Subquery blocks
/// (`CALL { ... }`, `EXISTS { ... }`) are preserved so patterns inside them
/// are still rewritten and validated.
fn blanked(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    // Stack of open `{` blocks: `true` means map literal (blanked), `false` means subquery (kept).
    let mut brace_stack: Vec<bool> = Vec::new();
    let mut blank_depth = 0usize;
    while i < bytes.len() {
        let blank = |out: &mut Vec<u8>, from: usize, to: usize| out[from..to.min(bytes.len())].iter_mut().for_each(|b| *b = b' ');
        match bytes[i] {
            b'\'' | b'"' => {
                let end = past_quote(bytes, i);
                blank(&mut out, i, end);
                i = end;
            }
            b'`' => {
                let end = past_quote(bytes, i);
                if blank_depth > 0 {
                    blank(&mut out, i, end);
                }
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = bytes[i..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |p| i + p);
                blank(&mut out, i, end);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..].find("*/").map_or(bytes.len(), |p| i + 2 + p + 2);
                blank(&mut out, i, end);
                i = end;
            }
            b'{' => {
                let should_blank = blank_depth > 0 || !is_subquery_brace(&out, i);
                brace_stack.push(should_blank);
                if should_blank {
                    blank_depth += 1;
                    out[i] = b' ';
                }
                i += 1;
            }
            b'}' => {
                if let Some(was_blanked) = brace_stack.pop() {
                    if was_blanked {
                        blank_depth = blank_depth.saturating_sub(1);
                        out[i] = b' ';
                    }
                }
                i += 1;
            }
            _ => {
                if blank_depth > 0 {
                    out[i] = b' ';
                }
                i += 1;
            }
        }
    }
    out
}

/// A name at `at` (plain or backticked) and where it ends.
fn name_at(text: &str, bytes: &[u8], at: usize) -> Option<(Name, usize)> {
    if bytes.get(at) == Some(&b'`') {
        let end = past_quote(bytes, at);
        let inner = text.get(at + 1..end.saturating_sub(1))?;
        return Some((Name { text: inner.to_string(), start: at, end }, end));
    }
    let len = bytes[at..].iter().take_while(|b| ident_byte(**b)).count();
    if len == 0 || bytes[at].is_ascii_digit() {
        return None;
    }
    Some((Name { text: text[at..at + len].to_string(), start: at, end: at + len }, at + len))
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && bytes[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// A node pattern starting at the `(` at `at`, and the index past its `)`.
/// `None` when the parentheses are not a node pattern.
fn node_at(text: &str, bytes: &[u8], at: usize) -> Option<(Node, usize)> {
    // A `(` right after a name is a function call: count(n), shortestPath(...).
    // After a keyword and a space it is a pattern: MATCH (n).
    if at > 0 && ident_byte(bytes[at - 1]) {
        return None;
    }
    let mut i = skip_space(bytes, at + 1);
    let mut node = Node::default();
    if let Some((name, end)) = name_at(text, bytes, i) {
        node.variable = Some(name.text);
        i = skip_space(bytes, end);
    }
    while bytes.get(i) == Some(&b':') {
        let (name, end) = name_at(text, bytes, skip_space(bytes, i + 1))?;
        node.labels.push(name);
        i = skip_space(bytes, end);
    }
    // A map literal was blanked; what is left must be the end.
    (bytes.get(i) == Some(&b')')).then_some((node, i + 1))
}

/// A relationship pattern starting at `at` (a `-` or `<`), and the index past
/// it. Accepts `--`, `-->`, `<--`, `-[...]-`, `-[...]->`, `<-[...]-`.
fn rel_at(text: &str, bytes: &[u8], at: usize) -> Option<(Rel, usize)> {
    let mut rel = Rel::default();
    let mut i = at;
    let mut back = false;
    if bytes.get(i) == Some(&b'<') {
        back = true;
        i += 1;
    }
    if bytes.get(i) != Some(&b'-') {
        return None;
    }
    i = skip_space(bytes, i + 1);
    if bytes.get(i) == Some(&b'[') {
        let close = i + bytes[i..].iter().position(|b| *b == b']')?;
        let inner_end = close;
        let mut j = skip_space(bytes, i + 1);
        if let Some((name, end)) = name_at(text, bytes, j) {
            rel.variable = Some(name.text);
            j = skip_space(bytes, end);
        }
        if bytes.get(j) == Some(&b':') {
            j = skip_space(bytes, j + 1);
            loop {
                let (name, end) = name_at(text, bytes, j)?;
                rel.types.push(name);
                j = skip_space(bytes, end);
                if bytes.get(j) == Some(&b'|') {
                    j = skip_space(bytes, j + 1);
                    if bytes.get(j) == Some(&b':') {
                        j = skip_space(bytes, j + 1);
                    }
                    continue;
                }
                break;
            }
        }
        if bytes.get(j) == Some(&b'*') {
            let range = String::from_utf8_lossy(&bytes[j + 1..inner_end]).replace(' ', "");
            let (unbounded, multi_hop) = match range.split_once("..") {
                Some((_, upper)) => (upper.is_empty(), upper.is_empty() || upper.parse::<usize>().is_ok_and(|u| u > 1)),
                None => (range.is_empty(), range.is_empty() || range.parse::<usize>().is_ok_and(|u| u > 1)),
            };
            rel.unbounded = unbounded;
            rel.multi_hop = multi_hop;
        }
        i = skip_space(bytes, close + 1);
        if bytes.get(i) != Some(&b'-') {
            return None;
        }
        i += 1;
    } else if bytes.get(i) != Some(&b'-') {
        return None;
    } else {
        i += 1;
    }
    let forward = bytes.get(i) == Some(&b'>');
    if forward {
        i += 1;
    }
    rel.forward = match (back, forward) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        (false, false) => None,
        (true, true) => return None,
    };
    Some((rel, i))
}

/// The keyword starting at `at`, upper-cased, when there is a word there.
fn word_at(bytes: &[u8], at: usize) -> Option<String> {
    if at > 0 && ident_byte(bytes[at - 1]) {
        return None;
    }
    let len = bytes[at..].iter().take_while(|b| ident_byte(**b)).count();
    (len > 0).then(|| String::from_utf8_lossy(&bytes[at..at + len]).to_ascii_uppercase())
}

/// Every pattern chain in `text`.
fn chains(text: &str) -> Vec<Chain> {
    let bytes = blanked(text);
    let mut out = Vec::new();
    let mut i = 0;
    // The MATCH clause being read, and the comma-separated part of it.
    let mut clause: Option<(usize, usize)> = None;
    let mut matches = 0;
    let mut depth = 0usize;
    while i < bytes.len() {
        if let Some(word) = word_at(&bytes, i) {
            let len = word.len();
            match word.as_str() {
                "MATCH" => {
                    clause = Some((matches, 0));
                    matches += 1;
                }
                "WHERE" | "WITH" | "RETURN" | "UNWIND" | "CREATE" | "MERGE" | "SET" | "DELETE" | "DETACH" | "REMOVE" | "ORDER" | "CALL" | "UNION" | "OPTIONAL" => clause = None,
                _ => {}
            }
            i += len;
            continue;
        }
        match bytes[i] {
            b'`' => {
                i = past_quote(&bytes, i);
                continue;
            }
            b',' if depth == 0 => {
                if let Some((c, part)) = clause {
                    clause = Some((c, part + 1));
                }
            }
            b'(' => {
                if let Some((first, mut end)) = node_at(text, &bytes, i) {
                    let mut chain = Chain { nodes: vec![first], rels: Vec::new(), clause };
                    loop {
                        let at = skip_space(&bytes, end);
                        let Some((rel, after)) = rel_at(text, &bytes, at) else { break };
                        let at = skip_space(&bytes, after);
                        if bytes.get(at) != Some(&b'(') {
                            break;
                        }
                        let Some((node, after)) = node_at(text, &bytes, at) else { break };
                        chain.rels.push(rel);
                        chain.nodes.push(node);
                        end = after;
                    }
                    out.push(chain);
                    i = end;
                    continue;
                }
                depth += 1;
            }
            b'}' => clause = None,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    out
}

/// A replacement made in a statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replacement {
    /// What was written: `Device` or `runs_on`.
    pub written: String,
    /// `label` or `type`.
    pub kind: String,
    /// The concept or relationship it names.
    pub means: String,
    /// What it became in the graph's terms.
    pub became: Vec<String>,
}

/// A statement in the graph's labels and types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rewritten {
    pub text: String,
    pub replacements: Vec<Replacement>,
    /// Names that are also a concept or relationship but were left as
    /// written, because the graph has a label or type of that name that
    /// means something else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kept>,
    pub drafts: Vec<String>,
}

/// A label or type left as written although it names a concept or relationship.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub written: String,
    /// `label` or `type`.
    pub kind: String,
    /// The concept or relationship of the same name, which it was not read as.
    pub concept: String,
    pub reason: String,
}

/// Why a statement could not be rewritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unanswerable {
    /// Concepts or relationships no label or type in the graph holds.
    pub missing: Vec<String>,
}

fn quote_name(name: &str) -> String {
    if name.bytes().all(ident_byte) && !name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        name.to_string()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

/// `text` with concept labels and relationship names replaced by what holds
/// them in `schema`.
pub fn rewrite(library: &Library, schema: &GraphSchema, text: &str) -> Result<Rewritten, Unanswerable> {
    let present_labels: BTreeSet<&str> = schema.labels.iter().filter(|l| l.count > 0).map(|l| l.name.as_str()).collect();
    let present_types: BTreeSet<&str> = schema.relationship_types.iter().filter(|t| t.count > 0).map(|t| t.name.as_str()).collect();
    // Replacements by position: (start, end, new text).
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut replacements: BTreeMap<(String, String), Replacement> = BTreeMap::new();
    let mut missing = BTreeSet::new();
    let (mut concepts, mut relationships) = (Vec::new(), Vec::new());
    let mut draft_mappings = BTreeSet::new();
    let mut kept: BTreeMap<String, Kept> = BTreeMap::new();
    for chain in chains(text) {
        for node in &chain.nodes {
            // `(n:A:B)` is already a union; each part is widened, and the
            // parts are written back together.
            if node.labels.is_empty() {
                continue;
            }
            let mut union: Vec<String> = Vec::new();
            let mut changed = false;
            for name in &node.labels {
                // A label the graph holds keeps the meaning the graph gives it
                // unless a mapping says it is exactly this concept: an ICIJ `Entity`
                // label is a company (an Organization), not every record.
                let concept = library.concept(&name.text).filter(|concept| {
                    let concept = &concept.value.name;
                    let own = present_labels.contains(name.text.as_str()) && !library.label(&name.text).iter().any(|m| m.to.eq_ignore_ascii_case(concept));
                    if own {
                        let meaning: Vec<&str> = library.label(&name.text).iter().map(|m| m.to.as_str()).collect();
                        kept.insert(name.text.clone(), Kept {
                            written: name.text.clone(),
                            kind: "label".into(),
                            concept: concept.clone(),
                            reason: if meaning.is_empty() {
                                format!("the graph has a label {} that no mapping says is the concept {concept}, so it was left as written", name.text)
                            } else {
                                format!("the graph has a label {} mapped to {}, not the concept {concept}, so it was left as written", name.text, meaning.join(", "))
                            },
                        });
                    }
                    !own
                });
                match concept {
                    Some(concept) => {
                        let concept = concept.value.name.clone();
                        let mapped_labels: Vec<(String, _)> = library
                            .labels_for(&concept)
                            .into_iter()
                            .filter(|(l, _)| present_labels.contains(l.as_str()))
                            .collect();
                        let mut labels: Vec<String> = mapped_labels.iter().map(|(l, _)| l.clone()).collect();
                        if present_labels.contains(name.text.as_str()) && !labels.contains(&name.text) {
                            labels.push(name.text.clone());
                        }
                        labels.sort();
                        labels.dedup();
                        if labels.is_empty() {
                            missing.insert(concept.clone());
                            continue;
                        }
                        for (label, mapped) in &mapped_labels {
                            if mapped.status == Status::Draft {
                                draft_mappings.insert(format!("mapping:label:{label}"));
                            }
                        }
                        concepts.push(concept.clone());
                        if labels != [name.text.clone()] {
                            changed = true;
                        }
                        replacements.insert(("label".into(), name.text.clone()), Replacement { written: name.text.clone(), kind: "label".into(), means: concept, became: labels.clone() });
                        union.extend(labels);
                    }
                    None => union.push(name.text.clone()),
                }
            }
            if changed {
                let start = node.labels.first().expect("labels").start;
                let end = node.labels.last().expect("labels").end;
                union.dedup();
                edits.push((start, end, union.iter().map(|l| quote_name(l)).collect::<Vec<_>>().join(":")));
            }
        }
        for rel in &chain.rels {
            if rel.types.is_empty() {
                continue;
            }
            let mut union: Vec<String> = Vec::new();
            let mut changed = false;
            for name in &rel.types {
                match library.relationship(&name.text) {
                    Some(relationship)
                        if present_types.contains(name.text.as_str())
                            && !library.rel_type(&name.text).iter().any(|m| m.to.eq_ignore_ascii_case(&relationship.value.name)) =>
                    {
                        let meaning: Vec<&str> = library.rel_type(&name.text).iter().map(|m| m.to.as_str()).collect();
                        let relationship = &relationship.value.name;
                        kept.insert(name.text.clone(), Kept {
                            written: name.text.clone(),
                            kind: "type".into(),
                            concept: relationship.clone(),
                            reason: if meaning.is_empty() {
                                format!("the graph has a relationship type {} that no mapping says is the relationship {relationship}, so it was left as written", name.text)
                            } else {
                                format!("the graph has a relationship type {} mapped to {}, not the relationship {relationship}, so it was left as written", name.text, meaning.join(", "))
                            },
                        });
                        union.push(name.text.clone());
                    }
                    Some(relationship) if !present_types.contains(name.text.as_str()) => {
                        let relationship = relationship.value.name.clone();
                        let mapped_types: Vec<(String, _)> = library
                            .types_for(&relationship)
                            .into_iter()
                            .filter(|(t, _)| present_types.contains(t.as_str()))
                            .collect();
                        let types: Vec<String> = mapped_types.iter().map(|(t, _)| t.clone()).collect();
                        if types.is_empty() {
                            missing.insert(relationship.clone());
                            continue;
                        }
                        for (rel_type, mapped) in &mapped_types {
                            if mapped.status == Status::Draft {
                                draft_mappings.insert(format!("mapping:type:{rel_type}"));
                            }
                        }
                        relationships.push(relationship.clone());
                        changed = true;
                        replacements.insert(("type".into(), name.text.clone()), Replacement { written: name.text.clone(), kind: "type".into(), means: relationship, became: types.clone() });
                        union.extend(types);
                    }
                    _ => union.push(name.text.clone()),
                }
            }
            if changed {
                let start = rel.types.first().expect("types").start;
                let end = rel.types.last().expect("types").end;
                let mut seen = BTreeSet::new();
                union.retain(|t| seen.insert(t.clone()));
                edits.push((start, end, union.iter().map(|t| quote_name(t)).collect::<Vec<_>>().join("|")));
            }
        }
    }
    if !missing.is_empty() {
        return Err(Unanswerable { missing: missing.into_iter().collect() });
    }
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut out = text.to_string();
    for (start, end, new) in edits {
        out.replace_range(start..end, &new);
    }
    let mut drafts: BTreeSet<String> = library.drafts(&concepts, &relationships).into_iter().collect();
    drafts.extend(draft_mappings);
    Ok(Rewritten { text: out, replacements: replacements.into_values().collect(), kept: kept.into_values().collect(), drafts: drafts.into_iter().collect() })
}

/// Something a statement asks that the graph cannot match, or that costs
/// more than it seems to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Issue {
    /// `error`: the pattern cannot match. `warning`: it can, but see why.
    pub severity: String,
    /// `unknown_label`, `unknown_type`, `wrong_direction`, `no_such_pattern`,
    /// `unbounded`, `cartesian`.
    pub kind: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<String>,
}

fn close<'a>(word: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let lower = word.to_lowercase();
    let mut scored: Vec<(usize, String)> = names
        .map(|n| (crate::util::edit_distance(&lower, &n.to_lowercase()), n.to_string()))
        .filter(|(d, n)| *d <= (n.len() / 3).max(2))
        .collect();
    scored.sort();
    scored.into_iter().take(3).map(|(_, n)| n).collect()
}

/// What in `text` the graph described by `schema` cannot match.
pub fn validate(schema: &GraphSchema, text: &str) -> Vec<Issue> {
    let labels: BTreeSet<&str> = schema.labels.iter().map(|l| l.name.as_str()).collect();
    let types: BTreeMap<&str, &Vec<(String, String)>> = schema.relationship_types.iter().map(|t| (t.name.as_str(), &t.patterns)).collect();
    let mut issues = BTreeSet::new();
    let issue = |severity: &str, kind: &str, message: String, suggestions: Vec<String>| Issue { severity: severity.into(), kind: kind.into(), message, suggestions };
    let found = chains(text);
    for chain in &found {
        for node in &chain.nodes {
            for name in node.labels.iter().filter(|n| !labels.contains(n.text.as_str())) {
                issues.insert(issue("error", "unknown_label", format!("the graph has no label {}", name.text), close(&name.text, labels.iter().copied())));
            }
        }
        for rel in &chain.rels {
            for name in rel.types.iter().filter(|n| !types.contains_key(n.text.as_str())) {
                issues.insert(issue("error", "unknown_type", format!("the graph has no relationship type {}", name.text), close(&name.text, types.keys().copied())));
            }
            if rel.unbounded {
                issues.insert(issue("warning", "unbounded", "a variable-length pattern has no upper bound: HawDB stops at 256 hops and fails rather than say there is no path; give one, such as *1..6".into(), Vec::new()));
            }
        }
        // Each single-hop pattern between labelled ends, against the patterns the graph holds.
        let large_graph = schema.relationship_count >= LARGE_GRAPH_RELATIONSHIPS;
        for (k, rel) in chain.rels.iter().enumerate() {
            let (a, b) = (&chain.nodes[k], &chain.nodes[k + 1]);
            if a.labels.is_empty() || b.labels.is_empty() || rel.types.is_empty() || rel.unbounded || rel.multi_hop || rel.forward.is_none() {
                continue;
            }
            let (from, to) = if rel.forward == Some(true) { (a, b) } else { (b, a) };
            // Skip pattern checking if any involved relationship type has no recorded
            // patterns in system.graph_statistics (incomplete statistics).
            if rel.types.iter().filter_map(|t| types.get(t.text.as_str())).any(|patterns| patterns.is_empty()) {
                continue;
            }
            let mut forward_hit = false;
            let mut backward_hit = false;
            for t in rel.types.iter().filter_map(|t| types.get(t.text.as_str())) {
                for (s, e) in t.iter() {
                    let s_in = |node: &Node| node.labels.iter().any(|l| &l.text == s);
                    let e_in = |node: &Node| node.labels.iter().any(|l| &l.text == e);
                    forward_hit |= s_in(from) && e_in(to);
                    backward_hit |= s_in(to) && e_in(from);
                }
            }
            if forward_hit || !rel.types.iter().all(|t| types.contains_key(t.text.as_str())) || !from.labels.iter().chain(&to.labels).all(|l| labels.contains(l.text.as_str())) {
                continue;
            }
            let shown = |node: &Node| node.labels.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(":");
            let via = rel.types.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join("|");
            let pattern = format!("(:{})-[:{via}]->(:{})", shown(from), shown(to));
            let severity = if large_graph { "warning" } else { "error" };
            if backward_hit {
                issues.insert(issue(severity, "wrong_direction", format!("the graph holds {via} only the other way round from {pattern}"), Vec::new()));
            } else {
                issues.insert(issue(severity, "no_such_pattern", format!("the graph holds no {pattern}"), Vec::new()));
            }
        }
    }
    // Comma-separated parts of one MATCH that share no variable.
    let mut by_clause: BTreeMap<usize, BTreeMap<usize, BTreeSet<String>>> = BTreeMap::new();
    for chain in &found {
        if let Some((clause, part)) = chain.clause {
            let variables = by_clause.entry(clause).or_default().entry(part).or_default();
            variables.extend(chain.nodes.iter().filter_map(|n| n.variable.clone()));
            variables.extend(chain.rels.iter().filter_map(|r| r.variable.clone()));
        }
    }
    for parts in by_clause.values().filter(|parts| parts.len() > 1) {
        let parts: Vec<&BTreeSet<String>> = parts.values().collect();
        for (i, part) in parts.iter().enumerate() {
            let shared = parts.iter().enumerate().any(|(j, other)| i != j && !part.is_disjoint(other));
            if !shared {
                issues.insert(issue("warning", "cartesian", "a MATCH joins patterns that share no variable, so every pair of their rows is returned".into(), Vec::new()));
            }
        }
    }
    issues.into_iter().collect()
}

/// A statement ready to run: in the graph's labels and types, and known to
/// be something the graph can match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prepared {
    /// The statement to run.
    pub statement: String,
    pub replacements: Vec<Replacement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kept>,
    /// Draft mappings and definitions the answer rests on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drafts: Vec<String>,
    /// What to know about the statement; none of these stops it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<Issue>,
}

/// Why a statement in the ontology's words was not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Concepts or relationships no label or type in the graph holds.
    Missing(Vec<String>),
    /// The rewritten statement cannot match the graph.
    Invalid { statement: String, issues: Vec<Issue> },
}

impl Refused {
    /// `not_investigable` or `invalid_query`, as the command line names them.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Missing(_) => "not_investigable",
            Self::Invalid { .. } => "invalid_query",
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(missing) => write!(f, "the graph holds nothing of {}", missing.join(", ")),
            Self::Invalid { issues, .. } => {
                let first = issues.iter().find(|issue| issue.severity == "error").map(|issue| issue.message.as_str()).unwrap_or_default();
                write!(f, "the statement cannot match this graph: {first}")
            }
        }
    }
}

/// `text` rewritten ([`rewrite`]) and checked ([`validate`]): what
/// `khonsu query --semantic`, a query tab in concepts mode and a page's
/// semantic query all run. An empty answer from the result is then "nothing
/// found", never "nothing here is called that".
pub fn prepare(library: &Library, schema: &GraphSchema, text: &str) -> Result<Prepared, Refused> {
    let rewritten = rewrite(library, schema, text).map_err(|unanswerable| Refused::Missing(unanswerable.missing))?;
    let issues = validate(schema, &rewritten.text);
    if issues.iter().any(|issue| issue.severity == "error") {
        return Err(Refused::Invalid { statement: rewritten.text, issues });
    }
    Ok(Prepared { statement: rewritten.text, replacements: rewritten.replacements, kept: rewritten.kept, drafts: rewritten.drafts, issues })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::schema::{LabelInfo, RelationshipTypeInfo};

    fn schema() -> GraphSchema {
        let label = |name: &str| LabelInfo { name: name.into(), count: 1, properties: vec![] };
        let rel = |name: &str, patterns: &[(&str, &str)]| RelationshipTypeInfo {
            name: name.into(),
            count: 1,
            properties: vec![],
            patterns: patterns.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        };
        GraphSchema {
            node_count: 4,
            relationship_count: 3,
            labels: vec![label("Host"), label("Server"), label("Process"), label("User")],
            relationship_types: vec![rel("RAN_ON", &[("Process", "Host")]), rel("EXEC_ON", &[("Process", "Server")]), rel("STARTED", &[("User", "Process")])],
            tables: vec![],
        }
    }

    fn library() -> Library {
        let mapping = r#"{"format": "khonsu-mapping", "version": 1, "id": "t", "revision": "1",
            "labels": [{"label": "Host", "concept": "Device"}, {"label": "Server", "concept": "Device"}, {"label": "User", "concept": "Account"},
                       {"label": "Process", "concept": "Process"}],
            "relationship_types": [{"type": "RAN_ON", "relationship": "runs_on"}, {"type": "EXEC_ON", "relationship": "runs_on"}]}"#;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.mapping.json");
        std::fs::write(&file, mapping).unwrap();
        Library::load_only(&[file])
    }

    #[test]
    fn concepts_and_relationships_become_the_graphs_labels_and_types() {
        let rewritten = rewrite(&library(), &schema(), "MATCH (p:Process)-[:runs_on]->(d:Device) WHERE d.name = 'a:Device' RETURN d").unwrap();
        assert_eq!(rewritten.text, "MATCH (p:Process)-[:EXEC_ON|RAN_ON]->(d:Host:Server) WHERE d.name = 'a:Device' RETURN d");
        let written: Vec<&str> = rewritten.replacements.iter().map(|r| r.written.as_str()).collect();
        assert_eq!(written, ["Device", "Process", "runs_on"]);
        assert!(!rewritten.drafts.contains(&"concept:Device".to_string()), "{:?}", rewritten.drafts);
        assert!(rewritten.drafts.contains(&"mapping:label:Host".to_string()), "{:?}", rewritten.drafts);
        assert!(rewritten.drafts.contains(&"mapping:type:RAN_ON".to_string()), "{:?}", rewritten.drafts);
    }

    #[test]
    fn a_prepared_statement_is_rewritten_and_checked_or_says_why_not() {
        let prepared = prepare(&library(), &schema(), "MATCH (p:Process)-[:runs_on]->(d:Device) RETURN d").unwrap();
        assert_eq!(prepared.statement, "MATCH (p:Process)-[:EXEC_ON|RAN_ON]->(d:Host:Server) RETURN d");
        assert_eq!(prepared.replacements.len(), 3);
        // A concept nothing in the graph holds is not an empty answer.
        let missing = prepare(&library(), &schema(), "MATCH (l:Location) RETURN l").unwrap_err();
        assert_eq!(missing, Refused::Missing(vec!["Location".into()]));
        assert_eq!((missing.kind(), missing.to_string()), ("not_investigable", "the graph holds nothing of Location".into()));
        // Neither is a label that is no concept and no label.
        let invalid = prepare(&library(), &schema(), "MATCH (d:Device)-[:RAN_ON]->(x:Nope) RETURN x").unwrap_err();
        assert_eq!(invalid.kind(), "invalid_query");
        assert!(invalid.to_string().contains("Nope"), "{invalid}");
    }

    #[test]
    fn labels_the_graph_has_and_maps_are_left_alone() {
        let text = "MATCH (u:User {name: 'x:Device'})-[:STARTED]->(p) // (:Device)\nRETURN count(p) AS n";
        let rewritten = rewrite(&library(), &schema(), text).unwrap();
        assert_eq!(rewritten.text, text);
    }

    #[test]
    fn a_label_the_graph_holds_keeps_the_meaning_the_graph_gives_it() {
        // ICIJ Offshore Leaks has an `Entity` label for companies: `(e:Entity)`
        // must count those, not every record mapped to anything.
        let mapping = r#"{"format": "khonsu-mapping", "version": 1, "id": "icij", "revision": "1",
            "labels": [{"label": "Entity", "concept": "Organization"}, {"label": "Officer", "concept": "Person"},
                       {"label": "Location", "concept": "Location"}, {"label": "Organization", "concept": "Organization"}],
            "relationship_types": [{"type": "officer_of", "relationship": "member_of"}, {"type": "owns", "relationship": "member_of"}]}"#;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("icij.mapping.json");
        std::fs::write(&file, mapping).unwrap();
        let library = Library::load_only(&[file]);
        let label = |name: &str| LabelInfo { name: name.into(), count: 1, properties: vec![] };
        let rel = |name: &str| RelationshipTypeInfo { name: name.into(), count: 1, properties: vec![], patterns: vec![] };
        let schema = GraphSchema {
            node_count: 4,
            relationship_count: 2,
            labels: vec![label("Entity"), label("Officer"), label("Location"), label("Organization"), label("Event")],
            relationship_types: vec![rel("officer_of"), rel("owns")],
            tables: vec![],
        };
        let rewritten = rewrite(&library, &schema, "MATCH (e:Entity)<-[:owns]-(o:Agent) RETURN count(e)").unwrap();
        assert_eq!(rewritten.text, "MATCH (e:Entity)<-[:owns]-(o:Entity:Officer:Organization) RETURN count(e)");
        let kept: Vec<(&str, &str)> = rewritten.kept.iter().map(|k| (k.kind.as_str(), k.written.as_str())).collect();
        assert_eq!(kept, [("label", "Entity"), ("type", "owns")]);
        assert!(rewritten.kept[0].reason.contains("mapped to Organization"), "{:?}", rewritten.kept);
        // A label of the concept's name that a mapping says is that concept is still widened.
        let rewritten = rewrite(&library, &schema, "MATCH (o:Organization) RETURN o").unwrap();
        assert_eq!(rewritten.text, "MATCH (o:Entity:Organization) RETURN o");
        assert!(rewritten.kept.is_empty());
        // An unmapped label of a concept's name is the graph's own, left alone.
        let rewritten = rewrite(&library, &schema, "MATCH (e:Event) RETURN e").unwrap();
        assert_eq!(rewritten.text, "MATCH (e:Event) RETURN e");
        assert_eq!(rewritten.kept.len(), 1);
    }

    #[test]
    fn a_concept_nothing_in_the_graph_holds_is_refused() {
        let err = rewrite(&library(), &schema(), "MATCH (l:Location) RETURN l").unwrap_err();
        assert_eq!(err.missing, ["Location"]);
    }

    #[test]
    fn validation_names_what_cannot_match() {
        let kinds = |text: &str| validate(&schema(), text).into_iter().map(|i| i.kind).collect::<Vec<_>>();
        assert!(kinds("MATCH (p:Process)-[:RAN_ON]->(h:Host) RETURN h").is_empty());
        assert_eq!(kinds("MATCH (h:Host)-[:RAN_ON]->(p:Process) RETURN h"), ["wrong_direction"]);
        assert_eq!(kinds("MATCH (u:User)-[:RAN_ON]->(h:Host) RETURN h"), ["no_such_pattern"]);
        assert_eq!(kinds("MATCH (h:Hots) RETURN h"), ["unknown_label"]);
        assert_eq!(validate(&schema(), "MATCH (h:Hots) RETURN h")[0].suggestions, ["Host"]);
        assert_eq!(kinds("MATCH (p:Process)-[:RAN_ONN]->(h) RETURN h"), ["unknown_type"]);
        assert_eq!(kinds("MATCH (u:User)-[:STARTED*]->(p) RETURN p"), ["unbounded"]);
        assert!(kinds("MATCH (u:User)-[:STARTED*1..3]->(p) RETURN p").is_empty());
        assert_eq!(kinds("MATCH (u:User), (h:Host) RETURN u, h"), ["cartesian"]);
        assert!(kinds("MATCH (u:User), (u)-[:STARTED]->(p) RETURN u, p").is_empty());
        // Backwards, either way, and a union of labels or types.
        assert!(kinds("MATCH (h:Host)<-[:RAN_ON]-(p:Process) RETURN h").is_empty());
        assert!(kinds("MATCH (p:Process)-[:RAN_ON]-(h:Host) RETURN h").is_empty());
        assert!(kinds("MATCH (p:Process)-[:RAN_ON|EXEC_ON]->(d:Host:Server) RETURN d").is_empty());
        // A function call is not a node pattern.
        assert!(kinds("MATCH (p:Process) RETURN count(p) AS n").is_empty());
        assert!(kinds("MATCH p = shortestPath((u:User)-[:STARTED*..4]->(h:Process)) RETURN p").is_empty());
        // Bounded multi-hop between labels with no 1-hop pattern must not be rejected as no_such_pattern.
        assert!(kinds("MATCH (u:User)-[:STARTED*1..3]->(h:Host) RETURN h").is_empty());
        // CALL { ... } and EXISTS { ... } subqueries are validated and rewritten rather than blanked.
        assert_eq!(kinds("CALL { MATCH (n:Ghost) RETURN n } RETURN n"), ["unknown_label"]);
        assert_eq!(kinds("MATCH (u:User) WHERE EXISTS { MATCH (u)-[:NOPE]->(h:Host) } RETURN u"), ["unknown_type"]);
        let rewritten_call = rewrite(&library(), &schema(), "CALL { MATCH (d:Device) RETURN d } RETURN d").unwrap();
        assert_eq!(rewritten_call.text, "CALL { MATCH (d:Host:Server) RETURN d } RETURN d");
        // Incomplete statistics on large graphs downgrade pattern errors to warnings; missing patterns are skipped.
        let mut large = schema();
        large.relationship_count = LARGE_GRAPH_RELATIONSHIPS;
        let large_issues = validate(&large, "MATCH (u:User)-[:RAN_ON]->(h:Host) RETURN h");
        assert_eq!(large_issues.len(), 1);
        assert_eq!((large_issues[0].kind.as_str(), large_issues[0].severity.as_str()), ("no_such_pattern", "warning"));
        let mut no_patterns = schema();
        no_patterns.relationship_types[0].patterns.clear();
        assert!(validate(&no_patterns, "MATCH (u:User)-[:RAN_ON]->(h:Host) RETURN h").is_empty());
    }
}
