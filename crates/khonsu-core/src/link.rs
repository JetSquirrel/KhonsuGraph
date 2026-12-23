//! Links between records of different sources.
//!
//! Every record belongs to one source, so two sources that report the same
//! address give two nodes, and a path from one source into the other stops
//! there. A [`Rule`] says once which values mean the same thing in which
//! sources; after every sync the records that match are linked.
//!
//! Rules live in the settings by graph path, as sources do, so a rebuilt graph
//! gets its links back. A link is worked out from the records, so it can always
//! be made again: records are never merged, and removing a rule removes its
//! links. A relationship written by hand is never touched, whatever its type.
//!
//! A wrong link invents a path, so a rule would rather miss one: see [`Skip`].
//! `docs/record-links.md` has the reasons.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};

use crate::engine::{normalize_path, Graph, PropValue, QueryError, RelationshipCreate};
use crate::evidence::{self, Confidence, CONFIDENCE_PROPERTY, EVIDENCE_PROPERTY};
use crate::explore::is_identifier;
use crate::merge::{ID_PROPERTY, SOURCE_PROPERTY, SYNCED_AT_PROPERTY};
use crate::schema::quote_ident;
use crate::settings::config_dir;
use crate::store;
use crate::util::unix_now;

/// The rule a link was made by. Only links carry it.
pub const RULE_PROPERTY: &str = "khonsu_rule";
/// The relationship that says two nodes are one thing. It has no direction,
/// though the engine stores one, so a walk follows it both ways.
pub const SAME_AS: &str = "SAME_AS";
/// Records that may share a value before it is left alone: a value on more
/// than this is likely a gateway or a placeholder, and names nothing.
pub const MAX_SHARED: usize = 20;
/// Links a preview lists; the rest are counted.
const SAMPLE: usize = 20;
/// Rows per read, under the engine's 100,000-row ceiling.
const READ_PAGE: usize = 50_000;
/// Links one rule may make. Past it the rule makes none: it is not saying
/// what its author meant.
const MAX_LINKS: usize = 200_000;

/// One side of a rule: a property of the nodes with a label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub label: String,
    pub property: String,
}

/// When two values are the same.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    #[default]
    Exact,
    IgnoreCase,
    /// Both read as addresses, so two spellings of one IPv6 address match.
    /// Addresses that mean another machine on each machine are left out.
    Ip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub from: End,
    pub to: End,
    #[serde(default = "same_as")]
    pub relationship: String,
    #[serde(default)]
    pub compare: Compare,
    /// The sources an equal value means the same thing in. Two networks that
    /// both use 10.0.0.0/8 don't belong in one rule.
    pub sources: Vec<String>,
}

fn same_as() -> String {
    SAME_AS.into()
}

impl Rule {
    /// What is wrong with the rule, if anything.
    pub fn validate(&self) -> Result<(), String> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if self.id.is_empty() || !self.id.chars().all(plain) {
            return Err(format!("the rule's id {:?} must be letters, digits, - and _", self.id));
        }
        for end in [&self.from, &self.to] {
            if end.label.trim().is_empty() {
                return Err("from and to each need a label".into());
            }
            if !is_identifier(&end.property) {
                return Err(format!("{:?} is not a property name", end.property));
            }
        }
        if !is_identifier(&self.relationship) {
            return Err(format!("{:?} is not a relationship type name", self.relationship));
        }
        if self.sources.iter().collect::<BTreeSet<_>>().len() < 2 {
            return Err("name at least two sources: a rule links records of different ones".into());
        }
        Ok(())
    }

    /// Whether both sides are the same property of the same label, so a pair
    /// has no order of its own.
    fn symmetric(&self) -> bool {
        self.from == self.to
    }

    /// `value` in the form it is compared in, or why it is not compared.
    fn key(&self, value: &Json) -> Result<String, Skip> {
        let text = match value {
            Json::Null => return Err(Skip::Empty),
            Json::String(text) => text.trim().to_string(),
            Json::Number(number) => number.to_string(),
            _ => return Err(Skip::NotText),
        };
        if text.is_empty() {
            return Err(Skip::Empty);
        }
        match self.compare {
            Compare::Exact => Ok(text),
            Compare::IgnoreCase => Ok(text.to_lowercase()),
            Compare::Ip => {
                // An interface after a % says where a link-local address is good.
                let bare = text.split('%').next().unwrap_or_default();
                let address = bare.parse::<IpAddr>().map_err(|_| Skip::NotAnAddress)?.to_canonical();
                if names_one_machine(&address) {
                    Ok(address.to_string())
                } else {
                    Err(Skip::LocalAddress)
                }
            }
        }
    }
}

/// Whether an address can say which machine is meant. Loopback, link-local,
/// multicast and unspecified ones mean another on each machine, or none.
fn names_one_machine(address: &IpAddr) -> bool {
    if address.is_loopback() || address.is_unspecified() || address.is_multicast() {
        return false;
    }
    match address {
        IpAddr::V4(v4) => !v4.is_link_local() && !v4.is_broadcast(),
        IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 != 0xfe80,
    }
}

/// Why something was not linked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    /// Records without the property, or with nothing in it.
    Empty,
    /// Records whose value is a list, a map or a yes/no.
    NotText,
    /// With `compare: ip`, records whose value is not an address.
    NotAnAddress,
    /// With `compare: ip`, records whose address means another machine on each.
    LocalAddress,
    /// Values more than [`MAX_SHARED`] records share.
    SharedByTooMany,
}

/// A rule and the graph it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredRule {
    graph: PathBuf,
    rule: Rule,
}

fn file() -> PathBuf {
    config_dir().join("links.json")
}

/// The rules for the graph at `path`, or why they can't be read.
pub fn rules_of(path: &Path) -> io::Result<Vec<Rule>> {
    let path = normalize_path(path);
    let stored: Vec<StoredRule> = store::read(&file())?.unwrap_or_default();
    Ok(stored.into_iter().filter(|stored| normalize_path(&stored.graph) == path).map(|stored| stored.rule).collect())
}

/// Saves a rule, in place of one with the same ID for the same graph.
pub fn save_rule(path: &Path, rule: Rule) -> io::Result<()> {
    let path = normalize_path(path);
    store::update(&file(), |stored: &mut Vec<StoredRule>| {
        stored.retain(|old| !(old.rule.id == rule.id && normalize_path(&old.graph) == path));
        stored.push(StoredRule { graph: path.clone(), rule });
        Ok::<_, io::Error>(())
    })
    .map(|_| ())
}

/// Forgets a rule. Says whether there was one.
pub fn forget_rule(path: &Path, id: &str) -> io::Result<bool> {
    let path = normalize_path(path);
    store::update(&file(), |stored: &mut Vec<StoredRule>| {
        let before = stored.len();
        stored.retain(|old| !(old.rule.id == id && normalize_path(&old.graph) == path));
        Ok::<_, io::Error>(stored.len() < before)
    })
    .map(|(found, _)| found)
}

/// A node a rule may link.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    /// `khonsu_id`.
    stable: String,
    source: String,
    id: i64,
}

/// A link a rule calls for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    from: Candidate,
    to: Candidate,
    evidence: String,
}

#[derive(Debug, Default)]
struct Plan {
    /// By the link's `khonsu_id`.
    links: BTreeMap<String, Link>,
    skipped: BTreeMap<Skip, u64>,
}

/// What a rule would do, with nothing written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Preview {
    pub links: usize,
    /// The first of them.
    pub sample: Vec<PreviewLink>,
    pub skipped: BTreeMap<Skip, u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviewLink {
    pub from: String,
    pub to: String,
    pub evidence: String,
}

/// What one rule came to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleReport {
    pub rule: String,
    /// Links the rule has now.
    pub links: u64,
    pub written: u64,
    pub removed: u64,
    pub skipped: BTreeMap<Skip, u64>,
}

/// One of the graph's links as it stands.
struct Existing {
    id: i64,
    from: i64,
    to: i64,
    rel_type: String,
    from_label: String,
    to_label: String,
    stable: String,
    evidence: String,
}

impl Graph {
    /// What `rule` would link as the graph is now.
    pub fn preview_links(&mut self, rule: &Rule) -> Result<Preview, QueryError> {
        let plan = self.plan_links(rule)?;
        Ok(Preview {
            links: plan.links.len(),
            sample: plan
                .links
                .into_values()
                .take(SAMPLE)
                .map(|link| PreviewLink { from: link.from.stable, to: link.to.stable, evidence: link.evidence })
                .collect(),
            skipped: plan.skipped,
        })
    }

    /// Brings the graph's links in line with `rules`: writes what is missing,
    /// removes what no longer follows, links of rules not among them included,
    /// and leaves the rest alone.
    pub fn apply_links(&mut self, rules: &[Rule]) -> Result<Vec<RuleReport>, QueryError> {
        // Every rule is worked out before anything is written.
        let plans = rules.iter().map(|rule| Ok((rule, self.plan_links(rule)?))).collect::<Result<Vec<_>, QueryError>>()?;
        let mut existing = self.existing_links(rules)?;
        let now = unix_now() as i64;
        let mut reports = Vec::new();
        let mut creates = Vec::new();
        let mut deletes: Vec<Existing> = Vec::new();
        for (rule, plan) in plans {
            let mut report = RuleReport {
                rule: rule.id.clone(),
                links: plan.links.len() as u64,
                written: 0,
                removed: 0,
                skipped: plan.skipped,
            };
            let mut standing: BTreeSet<String> = BTreeSet::new();
            for old in existing.remove(&rule.id).unwrap_or_default() {
                let wanted = plan.links.get(&old.stable).is_some_and(|link| {
                    old.rel_type == rule.relationship && old.from == link.from.id && old.to == link.to.id && old.evidence == link.evidence
                });
                // A second copy, from a write cut short, goes too.
                if !(wanted && standing.insert(old.stable.clone())) {
                    report.removed += 1;
                    deletes.push(old);
                }
            }
            for (stable, link) in plan.links {
                if standing.contains(&stable) {
                    continue;
                }
                report.written += 1;
                let text = |value: &str| PropValue::from_json(&json!(value));
                creates.push(RelationshipCreate {
                    source_label: rule.from.label.clone(),
                    source: link.from.id,
                    rel_type: rule.relationship.clone(),
                    target_label: rule.to.label.clone(),
                    target: link.to.id,
                    properties: BTreeMap::from([
                        (ID_PROPERTY.to_string(), text(&stable)),
                        (RULE_PROPERTY.to_string(), text(&rule.id)),
                        (CONFIDENCE_PROPERTY.to_string(), text(Confidence::Inferred.as_str())),
                        (EVIDENCE_PROPERTY.to_string(), text(&link.evidence)),
                        (SYNCED_AT_PROPERTY.to_string(), PropValue::from_json(&json!(now))),
                    ]),
                });
            }
            reports.push(report);
        }
        deletes.extend(existing.into_values().flatten());
        // Written first, so that a failure in between leaves a link twice, which
        // the next run puts right, and not gone.
        if !creates.is_empty() {
            self.create_relationships(creates)?;
        }
        let mut by_pattern: BTreeMap<(String, String, String), Vec<(i64, i64)>> = BTreeMap::new();
        for old in deletes {
            by_pattern.entry((old.from_label, old.rel_type, old.to_label)).or_default().push((old.id, old.from));
        }
        for ((from, rel_type, to), ids) in by_pattern {
            self.delete_relationships(&from, &rel_type, &to, &ids)?;
        }
        Ok(reports)
    }

    fn plan_links(&mut self, rule: &Rule) -> Result<Plan, QueryError> {
        rule.validate().map_err(|message| QueryError::new("rule", format!("link rule {}: {message}", rule.id)))?;
        let mut plan = Plan::default();
        let from = self.candidates(rule, &rule.from, &mut plan.skipped)?;
        let to = if rule.symmetric() { HashMap::new() } else { self.candidates(rule, &rule.to, &mut plan.skipped)? };
        for (key, mut starts) in from {
            starts.sort_unstable();
            let ends = if rule.symmetric() { starts.as_slice() } else { to.get(&key).map_or(&[][..], Vec::as_slice) };
            let pairs: Vec<(&Candidate, &Candidate)> = starts
                .iter()
                .flat_map(|a| ends.iter().map(move |b| (a, b)))
                .filter(|(a, b)| a.source != b.source && a.id != b.id && (!rule.symmetric() || a.stable < b.stable))
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let sharing: BTreeSet<i64> = starts.iter().chain(ends).map(|node| node.id).collect();
            if sharing.len() > MAX_SHARED {
                *plan.skipped.entry(Skip::SharedByTooMany).or_default() += 1;
                continue;
            }
            let shown = |property: &str| match evidence::masked(property, &json!(key)).0 {
                Json::String(text) => text,
                other => other.to_string(),
            };
            for (a, b) in pairs {
                let (left, right) = (&rule.from.property, &rule.to.property);
                let evidence = if left == right {
                    format!("{left} = {} in {} and {}", shown(left), a.source, b.source)
                } else {
                    // Masked if either name says it is a secret.
                    let value = if shown(left) == key { shown(right) } else { shown(left) };
                    format!("{left} in {} = {right} in {} = {value}", a.source, b.source)
                };
                let stable = format!("link:{}/{}~{}", rule.id, a.stable, b.stable);
                plan.links.insert(stable, Link { from: a.clone(), to: b.clone(), evidence });
                if plan.links.len() > MAX_LINKS {
                    return Err(QueryError::new("rule", format!("link rule {} would make more than {MAX_LINKS} links, so it made none", rule.id)));
                }
            }
        }
        Ok(plan)
    }

    /// The rule's sources' nodes on one side, by the value they are compared on.
    fn candidates(&mut self, rule: &Rule, end: &End, skipped: &mut BTreeMap<Skip, u64>) -> Result<HashMap<String, Vec<Candidate>>, QueryError> {
        let query = format!(
            "MATCH (n:{}) WHERE id(n) >= $from RETURN id(n) AS i, n.{ID_PROPERTY} AS k, n.{SOURCE_PROPERTY} AS s, n.{} AS v ORDER BY i LIMIT {READ_PAGE}",
            quote_ident(&end.label),
            quote_ident(&end.property),
        );
        let mut found: HashMap<String, Vec<Candidate>> = HashMap::new();
        self.each_row(&query, |row| {
            let text = |column: &str| row.get(column).and_then(Json::as_str);
            let (Some(id), Some(stable), Some(source)) = (row.get("i").and_then(Json::as_i64), text("k"), text("s")) else {
                return;
            };
            if !rule.sources.iter().any(|named| named == source) {
                return;
            }
            match rule.key(row.get("v").unwrap_or(&Json::Null)) {
                Ok(key) => found.entry(key).or_default().push(Candidate { stable: stable.into(), source: source.into(), id }),
                Err(why) => *skipped.entry(why).or_default() += 1,
            }
        })?;
        Ok(found)
    }

    /// Every link in the graph, by its rule. Only the types that can hold one
    /// are read, since reading them all costs a scan of the graph.
    fn existing_links(&mut self, rules: &[Rule]) -> Result<HashMap<String, Vec<Existing>>, QueryError> {
        let types: Vec<String> = self
            .schema()?
            .relationship_types
            .into_iter()
            .filter(|info| info.properties.iter().any(|name| name == RULE_PROPERTY) || rules.iter().any(|rule| rule.relationship == info.name))
            .map(|info| info.name)
            .collect();
        let mut found: HashMap<String, Vec<Existing>> = HashMap::new();
        for rel_type in types {
            let query = format!(
                "MATCH (a)-[r:{}]->(b) WHERE id(r) >= $from RETURN id(r) AS i, id(a) AS a, id(b) AS b, labels(a) AS la, labels(b) AS lb, \
                 r.{RULE_PROPERTY} AS u, r.{ID_PROPERTY} AS k, r.{EVIDENCE_PROPERTY} AS e ORDER BY i LIMIT {READ_PAGE}",
                quote_ident(&rel_type)
            );
            self.each_row(&query, |row| {
                let text = |column: &str| row.get(column).and_then(Json::as_str).unwrap_or_default().to_string();
                let number = |column: &str| row.get(column).and_then(Json::as_i64);
                let label = |column: &str| row.get(column).and_then(|labels| labels.get(0)).and_then(Json::as_str).map(String::from);
                let rule = text("u");
                let (Some(id), Some(from), Some(to), Some(from_label), Some(to_label)) = (number("i"), number("a"), number("b"), label("la"), label("lb")) else {
                    return;
                };
                if !rule.is_empty() {
                    found.entry(rule).or_default().push(Existing {
                        id,
                        from,
                        to,
                        rel_type: rel_type.clone(),
                        from_label,
                        to_label,
                        stable: text("k"),
                        evidence: text("e"),
                    });
                }
            })?;
        }
        Ok(found)
    }

    /// Every row of `query`, which takes `$from`, returns the internal ID as
    /// `i`, and is ordered by it and limited to [`READ_PAGE`].
    fn each_row(&mut self, query: &str, mut take: impl FnMut(&Map<String, Json>)) -> Result<(), QueryError> {
        let mut from = 0_i64;
        loop {
            let page = self.raw_cypher_named(query, &Map::from_iter([("from".to_string(), json!(from))]))?;
            page.iter().for_each(&mut take);
            match page.last().and_then(|row| row.get("i")).and_then(Json::as_i64) {
                Some(last) if page.len() >= READ_PAGE => from = last + 1,
                _ => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(compare: Compare) -> Rule {
        let end = End { label: "IP".into(), property: "name".into() };
        Rule {
            id: "same-ip".into(),
            from: end.clone(),
            to: end,
            relationship: SAME_AS.into(),
            compare,
            sources: vec!["a".into(), "b".into()],
        }
    }

    #[test]
    fn two_spellings_of_an_address_are_one() {
        let ip = rule(Compare::Ip);
        assert_eq!(ip.key(&json!("2001:DB8:0:0:0:0:0:1")), ip.key(&json!("2001:db8::1")));
        assert_eq!(ip.key(&json!("::ffff:10.0.0.7")), Ok("10.0.0.7".into()));
        assert_eq!(ip.key(&json!(" 10.0.0.7 ")), Ok("10.0.0.7".into()));
        assert_eq!(ip.key(&json!("web-1")), Err(Skip::NotAnAddress));
    }

    #[test]
    fn an_address_every_machine_has_names_none() {
        let ip = rule(Compare::Ip);
        for local in ["127.0.0.1", "::1", "0:0:0:0:0:0:0:1", "0.0.0.0", "::", "169.254.1.2", "fe80:0:0:0:3816:b2ee:1b9b:324b", "fe80::1%en0", "224.0.0.1", "255.255.255.255", "::ffff:127.0.0.1"] {
            assert_eq!(ip.key(&json!(local)), Err(Skip::LocalAddress), "{local}");
        }
        for named in ["10.0.0.7", "172.18.39.6", "8.8.8.8", "fd00::1"] {
            assert!(ip.key(&json!(named)).is_ok(), "{named}");
        }
    }

    #[test]
    fn values_compare_as_the_rule_says() {
        assert_ne!(rule(Compare::Exact).key(&json!("Ann")), rule(Compare::Exact).key(&json!("ann")));
        assert_eq!(rule(Compare::IgnoreCase).key(&json!("Ann")), rule(Compare::IgnoreCase).key(&json!("ann")));
        assert_eq!(rule(Compare::Exact).key(&json!("  ")), Err(Skip::Empty));
        assert_eq!(rule(Compare::Exact).key(&Json::Null), Err(Skip::Empty));
        assert_eq!(rule(Compare::Exact).key(&json!(["a"])), Err(Skip::NotText));
    }

    #[test]
    fn a_rule_that_cannot_work_is_refused() {
        assert_eq!(rule(Compare::Ip).validate(), Ok(()));
        let one = Rule { sources: vec!["a".into(), "a".into()], ..rule(Compare::Ip) };
        assert!(one.validate().unwrap_err().contains("two sources"));
        let bad = Rule { relationship: "SAME AS".into(), ..rule(Compare::Ip) };
        assert!(bad.validate().is_err());
        // A misspelled field is an error, not a default.
        let typo = json!({"id": "x", "from": {"label": "IP", "property": "name"}, "to": {"label": "IP", "property": "name"}, "compear": "ip", "sources": ["a", "b"]});
        assert!(serde_json::from_value::<Rule>(typo).is_err());
    }
}
