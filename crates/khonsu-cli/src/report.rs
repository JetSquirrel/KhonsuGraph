//! `khonsu investigate report`: check a kept template run, export it, and make
//! it again. See `khonsu_core::report` and `docs/reports.md`.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use clap::{Args, Subcommand};
use khonsu_core::report::Report;
use khonsu_core::{normalize_path, settings, AccessMode, Graph};
use serde_json::{json, Value};

use crate::{key_values, CliError, PROGRAM};

#[derive(Subcommand)]
pub enum ReportCommand {
    /// Whether the file is as it was written: its digest, its result ID and the records its findings cite.
    Verify(FileArg),
    /// Write the report for a person to read (Markdown), or a finding's path for the window to show.
    Export(ExportArgs),
    /// Make the run again and say which findings are the same, new or gone. The report is not changed.
    Replay(ReplayArgs),
}

#[derive(Args)]
pub struct FileArg {
    /// The report file.
    file: PathBuf,
}

#[derive(Args)]
pub struct ExportArgs {
    /// The report file.
    file: PathBuf,
    /// Write the whole report as Markdown to this file.
    #[arg(long)]
    markdown: Option<PathBuf>,
    /// Write a finding's path to this `.investigation` file, which `khonsu open` shows in the window. Needs --finding.
    #[arg(long, requires = "finding")]
    investigation: Option<PathBuf>,
    /// The finding whose path to write.
    #[arg(long)]
    finding: Option<String>,
    /// Use this graph for --investigation instead of the one the report names.
    #[arg(long, short = 'd')]
    db: Option<PathBuf>,
    /// Replace the files if they exist.
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
pub struct ReplayArgs {
    /// The report file.
    file: PathBuf,
    /// Use this graph instead of the one the report names.
    #[arg(long, short = 'd')]
    db: Option<PathBuf>,
    /// A parameter to change, or to give again when the report masked it: `name=value`.
    #[arg(long = "param", short = 'p')]
    params: Vec<String>,
}

pub fn report(command: ReportCommand) -> Result<Value, CliError> {
    match command {
        ReportCommand::Verify(args) => {
            let report = Report::load(&args.file)?;
            let checked = report.verify();
            let mut out = json!(checked);
            out["template"] = json!(report.template.id);
            out["created_at"] = json!(report.created_at);
            out["complete"] = json!(report.run.complete);
            out["findings"] = json!(report.run.findings.len());
            if !checked.ok {
                return Err(CliError {
                    kind: "invalid".into(),
                    message: checked.problems.join(" "),
                    detail: Box::new(out),
                    code: 1,
                });
            }
            Ok(out)
        }
        ReportCommand::Export(args) => export(args),
        ReportCommand::Replay(args) => replay(args),
    }
}

fn graph_of(report: &Report, db: &Option<PathBuf>) -> Result<Graph, CliError> {
    let path = db.clone().unwrap_or_else(|| report.run.graph.clone());
    if !path.is_dir() {
        return Err(CliError::new("graph_missing", format!("the graph {} is not there; pass --db to use another", path.display())));
    }
    Ok(Graph::open(&path, AccessMode::ReadOnly, PROGRAM)?)
}

fn export(args: ExportArgs) -> Result<Value, CliError> {
    if args.markdown.is_none() && args.investigation.is_none() {
        return Err(CliError::usage("say what to write: --markdown FILE, or --investigation FILE --finding ID"));
    }
    let report = Report::load(&args.file)?;
    let checked = report.verify();
    let mut out = json!({ "verified": checked.ok, "problems": checked.problems });
    if let Some(path) = &args.markdown {
        if !args.force && path.exists() {
            return Err(CliError::new("exists", format!("{} already exists; pass --force to replace it", path.display())));
        }
        let mut text = report.to_markdown();
        if !checked.ok {
            text = format!("> **This report did not verify.** {}\n\n{text}", checked.problems.join(" "));
        }
        khonsu_core::store::write_bytes(path, text.as_bytes())?;
        out["markdown"] = json!(normalize_path(path));
    }
    if let (Some(path), Some(finding)) = (&args.investigation, &args.finding) {
        let mut graph = graph_of(&report, &args.db)?;
        let saved = graph.investigation_of(&report, finding, &settings::load_sources(), &AtomicBool::new(false))??;
        saved.save(path, args.force)?;
        out["investigation"] = json!(normalize_path(path));
        out["open_with"] = json!(format!("khonsu open {}", path.display()));
    }
    Ok(out)
}

fn replay(args: ReplayArgs) -> Result<Value, CliError> {
    let report = Report::load(&args.file)?;
    let checked = report.verify();
    let mut graph = graph_of(&report, &args.db)?;
    let replayed = report.replay(&mut graph, &key_values(&args.params)?, &settings::load_sources(), &AtomicBool::new(false))?;
    let mut out = json!(replayed);
    out["verified"] = json!(checked.ok);
    out["problems"] = json!(checked.problems);
    Ok(out)
}
