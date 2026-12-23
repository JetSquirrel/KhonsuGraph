//! `khonsu graph link`: rules that link records of different sources. See
//! `khonsu_core::link`.

use std::io::Read as _;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use khonsu_core::link::{self, Rule};
use khonsu_core::rebuild::try_sources_of;
use khonsu_core::{normalize_path, AccessMode, Graph};
use serde_json::{json, Value};

use crate::{resolve_db, CliError, DbArg, PROGRAM};

#[derive(Subcommand)]
pub enum LinkCommand {
    /// What a rule would link and what it would leave out. Nothing is written.
    Preview(RuleArgs),
    /// Save a rule and link what it matches now; every later sync applies it again.
    Add {
        #[command(flatten)]
        rule: RuleArgs,
        /// Replace the graph's rule with the same id.
        #[arg(long)]
        force: bool,
    },
    /// The graph's rules.
    List {
        #[command(flatten)]
        db: DbArg,
    },
    /// Forget a rule and remove its links. The records stay.
    Remove {
        /// The rule's id.
        id: String,
        #[command(flatten)]
        db: DbArg,
    },
}

#[derive(Args)]
pub struct RuleArgs {
    /// The rule as JSON (`-` for stdin): {"id", "from": {"label", "property"}, "to": {"label", "property"}, "sources": [two or more source IDs]}, and optionally "compare" (exact, ignore_case or ip) and "relationship" (SAME_AS unless given).
    #[arg(long)]
    file: PathBuf,
    #[command(flatten)]
    db: DbArg,
}

/// The rule in the file and the graph it is for, once the rule could work there.
fn read(args: &RuleArgs) -> Result<(Rule, PathBuf), CliError> {
    let path = resolve_db(&args.db)?;
    let mut text = String::new();
    if args.file.as_os_str() == "-" {
        std::io::stdin().read_to_string(&mut text)?;
    } else {
        text = std::fs::read_to_string(&args.file)?;
    }
    let rule: Rule = serde_json::from_str(&text).map_err(|err| CliError::new("rule", format!("not a link rule: {err}")))?;
    rule.validate().map_err(|message| CliError::new("rule", message))?;
    let known: Vec<String> = try_sources_of(&path)?.into_iter().map(|source| source.id).collect();
    if let Some(missing) = rule.sources.iter().find(|id| !known.contains(id)) {
        return Err(CliError::new("rule", format!("{missing:?} is not a source of {}. Its sources: {}", path.display(), known.join(", "))));
    }
    Ok((rule, path))
}

pub fn link(command: LinkCommand) -> Result<Value, CliError> {
    match command {
        LinkCommand::Preview(args) => {
            let (rule, path) = read(&args)?;
            let mut graph = Graph::open(&path, AccessMode::ReadOnly, PROGRAM)?;
            Ok(json!({ "rule": rule, "preview": graph.preview_links(&rule)? }))
        }
        LinkCommand::Add { rule: args, force } => {
            let (rule, path) = read(&args)?;
            if !force && link::rules_of(&path)?.iter().any(|old| old.id == rule.id) {
                return Err(CliError::new("exists", format!("the graph already has a rule {:?}; --force replaces it", rule.id)));
            }
            let mut graph = Graph::open(&path, AccessMode::ReadWrite, PROGRAM)?;
            // A rule that can't be worked out is not saved, or every sync would warn of it.
            graph.preview_links(&rule)?;
            link::save_rule(&path, rule.clone())?;
            let links = graph.apply_links(&link::rules_of(&path)?)?;
            Ok(json!({ "added": rule, "links": links }))
        }
        LinkCommand::List { db } => {
            let path = resolve_db(&db)?;
            Ok(json!({ "graph": normalize_path(&path), "rules": link::rules_of(&path)? }))
        }
        LinkCommand::Remove { id, db } => {
            let path = resolve_db(&db)?;
            // Opened first: with the graph in use elsewhere its links could not go, and the rule should stay.
            let mut graph = Graph::open(&path, AccessMode::ReadWrite, PROGRAM)?;
            if !link::forget_rule(&path, &id)? {
                return Err(CliError::new("not_found", format!("the graph has no rule {id:?}")));
            }
            let links = graph.apply_links(&link::rules_of(&path)?)?;
            Ok(json!({ "removed": id, "links": links }))
        }
    }
}
