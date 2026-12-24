//! An investigation report as a page shows it: what a `findings` block draws,
//! and the first page of a report, for an agent to work on from.
//!
//! A page never copies a finding into its own text. It names the report's
//! file, so what the reader sees is what `khonsu investigate report verify`
//! checks, and a page says when that file has been changed by hand.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use khonsu_core::evidence::{Evidence, Kind};
use khonsu_core::report::Report;
use khonsu_core::template::{Class, Finding};
use khonsu_core::util::format_rfc3339;
use serde::Serialize;
use serde_json::{json, Value as Json};

use crate::model::{FORMAT, VERSION};

/// The most records a drafted page's graph asks for: a list past this is a
/// query nobody reads, over a graph nobody can.
const DRAFT_RECORDS: usize = 200;
/// The most open questions a drafted page lists as next steps.
const DRAFT_STEPS: usize = 8;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportView {
    pub name: String,
    pub question: String,
    /// What its findings do and do not show.
    pub claim: String,
    pub created_at: String,
    /// False when something was not looked at: a finding not here means nothing.
    pub complete: bool,
    pub gaps: Vec<String>,
    /// Why the file does not hold together, as `verify` says; empty when it does.
    pub problems: Vec<String>,
    /// Findings the run's own cap left out.
    pub truncated: usize,
    pub findings: Vec<FindingView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingView {
    pub id: String,
    /// `observation`, what a source reported, or `derived`, worked out from that.
    pub class: Class,
    pub name: String,
    pub summary: String,
    pub rule: String,
    pub verdict: Option<String>,
    pub values: Vec<(String, String)>,
    pub hops: Vec<String>,
    pub confidence: Option<String>,
    pub conditions: Vec<ConditionView>,
    pub unknowns: Vec<String>,
    pub assumptions: Vec<String>,
    pub evidence: Vec<EvidenceView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConditionView {
    pub statement: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvidenceView {
    pub id: String,
    /// Its labels, or a relationship's type.
    pub types: String,
    pub source: Option<String>,
    pub properties: Vec<(String, String)>,
}

/// `report` as written in a page, as a path. A page is a file someone may have
/// been sent: it reads a report from its own folder down, nowhere else.
pub fn path_beside(page: &Path, report: &str) -> Result<PathBuf, String> {
    beside(page, "report", report)
}

/// A file or folder the page names under `key`, in its own folder or below.
pub fn beside(page: &Path, key: &str, written: &str) -> Result<PathBuf, String> {
    let relative = Path::new(written);
    if written.contains('\\') || !relative.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        return Err(format!("{key} {written:?}: give a path from the page's own folder, without .."));
    }
    Ok(page.parent().unwrap_or(Path::new("")).join(relative))
}

/// The report `page` names, or why it does not read.
pub fn load(page: &Path, report: &str) -> Result<Report, String> {
    let path = path_beside(page, report)?;
    // The error names the file already.
    Report::load(&path).map_err(|error| error.message)
}

fn words(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn evidence_view(record: &Evidence) -> EvidenceView {
    EvidenceView {
        id: record.evidence_id.clone(),
        types: record.types.join(", "),
        source: record.source.known().cloned(),
        properties: record.properties.iter().map(|(key, value)| (key.clone(), words(value))).collect(),
    }
}

fn finding_view(finding: &Finding, records: &HashMap<&str, &Evidence>) -> FindingView {
    let status = |condition: &Json| condition.as_str().unwrap_or_default().replace('_', " ");
    FindingView {
        id: finding.finding_id.clone(),
        class: finding.class,
        name: finding.resource_name.known().cloned().unwrap_or_else(|| finding.summary.clone()),
        summary: finding.summary.clone(),
        rule: finding.rule_id.clone(),
        verdict: finding.verdict.known().cloned(),
        values: finding.values.iter().map(|(column, value)| (column.clone(), words(value))).collect(),
        hops: finding.path.as_ref().map(|path| path.hops.clone()).unwrap_or_default(),
        confidence: finding.path.as_ref().and_then(|path| path.confidence.known()).map(|confidence| confidence.as_str().to_string()),
        conditions: finding
            .conditions
            .iter()
            .map(|c| ConditionView { statement: c.statement.clone(), status: status(&json!(c.status)), detail: c.detail.clone() })
            .collect(),
        unknowns: finding.unknowns.clone(),
        assumptions: finding.assumptions.clone(),
        evidence: finding.evidence_ids.iter().filter_map(|id| records.get(id.as_str())).map(|record| evidence_view(record)).collect(),
    }
}

/// `report` as the window draws it, every finding included: a block shows the
/// ones its `only` names.
pub fn view(report: &Report) -> ReportView {
    let run = &report.run;
    let records: HashMap<&str, &Evidence> = run.evidence.iter().map(|record| (record.evidence_id.as_str(), record)).collect();
    ReportView {
        name: run.template.name.clone(),
        question: run.template.question.clone(),
        claim: run.template.claim.clone(),
        created_at: format_rfc3339(report.created_at),
        complete: run.complete,
        gaps: run.gaps.clone(),
        problems: report.verify().problems,
        truncated: run.truncated,
        findings: run.findings.iter().map(|finding| finding_view(finding, &records)).collect(),
    }
}

/// The IDs of `only` the report has no finding for.
pub fn missing<'a>(report: &Report, only: &'a [String]) -> Vec<&'a str> {
    let ids = report.run.finding_ids();
    only.iter().map(String::as_str).filter(|id| !ids.contains(id)).collect()
}

/// A page for `report`, whose file the page will name as `file`: the question
/// and what its answer is worth, the findings, and the records behind them
/// drawn from the open graph. A start, for an agent to cut and add to.
pub fn draft(report: &Report, file: &str) -> Json {
    let run = &report.run;
    let ids = |kind: Kind, prefix: &str| -> Vec<String> {
        run.evidence
            .iter()
            .filter(|record| record.kind == kind && record.stable)
            .filter_map(|record| record.evidence_id.strip_prefix(prefix).map(String::from))
            .collect()
    };
    let relationships = ids(Kind::Relationship, "rel:");
    let nodes = ids(Kind::Node, "node:");
    // Relationships bring their ends with them; nodes alone are drawn alone.
    let (statement, mut wanted) = if relationships.is_empty() {
        ("MATCH (n) WHERE n.khonsu_id IN [IDS] RETURN n", nodes)
    } else {
        ("MATCH (a)-[r]->(b) WHERE r.khonsu_id IN [IDS] RETURN a, r, b", relationships)
    };
    let total = wanted.len();
    wanted.truncate(DRAFT_RECORDS);

    let mut steps: Vec<&String> = Vec::new();
    for open in run.gaps.iter().chain(run.findings.iter().flat_map(|finding| &finding.unknowns)) {
        if steps.len() < DRAFT_STEPS && !steps.contains(&open) {
            steps.push(open);
        }
    }

    let mut intro = vec![json!(run.template.question)];
    if !run.template.claim.is_empty() {
        intro.extend([json!(""), json!(run.template.claim)]);
    }
    let mut queries = json!({});
    let findings = json!({"type": "findings", "title": "Findings"});
    let shown = if wanted.is_empty() {
        findings
    } else {
        let literals: Vec<String> = wanted.iter().map(|id| format!("'{}'", id.replace('\\', "\\\\").replace('\'', "\\'"))).collect();
        queries["evidence"] = json!({"cypher": statement.replace("IDS", &literals.join(", "))});
        let title = if total > wanted.len() { format!("Evidence (first {} of {total} records)", wanted.len()) } else { "Evidence".into() };
        json!({"type": "row", "size": {"weight": 1}, "children": [
            findings,
            {"type": "graph", "query": "evidence", "title": title},
        ]})
    };
    let mut children = vec![json!({"type": "text", "id": "question", "title": run.template.name, "text": intro}), shown];
    if !steps.is_empty() {
        children.push(json!({"type": "steps", "title": "Not settled yet", "items": steps}));
    }
    json!({
        "format": FORMAT,
        "version": VERSION,
        "title": run.template.name,
        "report": file,
        "queries": queries,
        "root": {"type": "column", "children": children},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_read_from_the_pages_own_folder_down() {
        let page = Path::new("/work/case/a.page");
        assert_eq!(path_beside(page, "db.report.json").unwrap(), Path::new("/work/case/db.report.json"));
        assert_eq!(path_beside(page, "runs/1.json").unwrap(), Path::new("/work/case/runs/1.json"));
        for outside in ["../x.json", "/etc/passwd", "runs/../../x.json", "..\\x.json"] {
            assert!(path_beside(page, outside).unwrap_err().contains("own folder"), "{outside}");
        }
    }
}
