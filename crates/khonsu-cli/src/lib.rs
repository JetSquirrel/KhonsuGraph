//! `khonsu`: windowless access to KhonsuGraph graphs for agents and scripts.
//!
//! Every command prints one JSON document on stdout. Failures print
//! `{"error": {...}}` and exit non-zero; so does a rebuild that left a
//! source out, after its report (`failed`). Graphs open read-only unless a
//! command needs to write and `--write` is given.
//!
//! There is no separate executable: the app runs [`run`] when it is called
//! as `khonsu`, or with a subcommand or a flag (see the app's `main.rs`).

mod analyze;
mod approval;
mod page;
mod evidence;
mod explore;
mod investigation;
mod link;
mod marketplace;
mod ontology;
mod plugin_analysis;
mod report;
mod snapshot;
mod template;

use clap::{Args, Parser, Subcommand};
use khonsu_core::plugin::{self, SyncEvent};
use khonsu_core::protocol::{FieldKind, SyncMode};
use khonsu_core::settings::{self, Source};
use khonsu_core::{normalize_path, secrets, AccessMode, Graph, Language, OpenError, QueryError, QueryOptions};
use serde_json::{json, Map, Value};
use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const PROGRAM: &str = "khonsu CLI";
pub(crate) const NOT_ENFORCED: &str = "A plugin runs as you and is not sandboxed: its declared permissions are not enforced.";

#[derive(Parser)]
#[command(name = "khonsu", version, about = "KhonsuGraph command line: query HawDB graphs and sync data sources, with JSON output")]
struct Cli {
    /// Pretty-print JSON output.
    #[arg(long, global = true)]
    pretty: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone)]
struct DbArg {
    /// Graph directory. Defaults to $KHONSU_DB, then the graph last opened in the app.
    #[arg(long, short = 'd')]
    db: Option<PathBuf>,
}

#[derive(Args)]
struct QueryText {
    /// Cypher query text.
    #[arg(long, conflicts_with_all = ["sql", "file"])]
    cypher: Option<String>,
    /// PostgreSQL-dialect SQL text.
    #[arg(long, conflicts_with = "file")]
    sql: Option<String>,
    /// Read the query from a file (`-` for stdin); `.sql` files are SQL.
    #[arg(long)]
    file: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Run a Cypher or SQL query and print rows as JSON.
    Query {
        #[command(flatten)]
        db: DbArg,
        #[command(flatten)]
        text: QueryText,
        /// Parameter `name=value`; value is parsed as JSON when it can be. SQL uses `1=..`, `2=..` for $1, $2.
        #[arg(long = "param", short = 'p')]
        params: Vec<String>,
        /// Rows to print; the rest are dropped and `truncated` is true.
        #[arg(long, default_value_t = 200)]
        max_rows: usize,
        /// Open the graph for writing (needed for CREATE, MERGE, INSERT, ...).
        #[arg(long, conflicts_with_all = ["semantic", "validate_only"])]
        write: bool,
        /// Cypher in the ontology's words: a concept as a label (`(d:Device)`) and a relationship as a type (`[:runs_on]`) become what holds them in this graph, and the rewritten statement is checked before it runs read-only.
        #[arg(long)]
        semantic: bool,
        /// Check the Cypher against the graph's labels, types and patterns, and run nothing. With --semantic, the rewritten statement is checked.
        #[arg(long)]
        validate_only: bool,
        /// With --semantic: also read ontology and mapping files from this file or folder. Repeatable.
        #[arg(long = "ontology")]
        ontology: Vec<PathBuf>,
    },
    /// Labels, relationship types, properties and tables. Read this before querying.
    Schema {
        #[command(flatten)]
        db: DbArg,
    },
    /// Show a graph, a .page file or a query in the window, or read what it shows (--state).
    Open(page::OpenArgs),
    /// A graph itself: create and rebuild it, explain a query, walk, analyze and snapshot it, and what its labels mean.
    Graph {
        #[command(subcommand)]
        command: GraphCommand,
    },
    /// Pages (.page): JSON that lays out blocks over a graph and a report. Start, check and review them.
    Page {
        #[command(subcommand)]
        command: PageCommand,
    },
    /// Data-source plugins, and the marketplaces they come from.
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Configured data sources.
    Source {
        #[command(subcommand)]
        command: SourceCommand,
    },
    /// Save and reopen investigations, run investigation templates, and work with the reports they keep.
    Investigate {
        #[command(subcommand)]
        command: InvestigateCommand,
    },
}

#[derive(Subcommand)]
enum GraphCommand {
    /// Create a new, empty graph directory.
    Init { path: PathBuf },
    /// Make a graph written by an older HawDB (kind `old_format`) again from
    /// its data sources. The old directory is kept beside it as
    /// `<name>.hawdb-old`; anything written by hand is not carried over.
    /// Exits 1 when a source failed (`failed` says why); `khonsu plugin sync
    /// --source ID` fills it in afterwards.
    Rebuild {
        #[command(flatten)]
        db: DbArg,
        /// No progress lines on stderr.
        #[arg(long, short = 'q')]
        quiet: bool,
    },
    /// Show the plan HawDB chooses for a query.
    Explain {
        #[command(flatten)]
        db: DbArg,
        #[command(flatten)]
        text: QueryText,
    },
    /// Graph algorithms after networkx: PageRank, betweenness, components, communities, paths and more; and nodes similar to one, or unlike their label.
    Analyze(analyze::AnalyzeArgs),
    /// Follow relationships from chosen nodes, within caps, and say when a cap or a filter limited the answer.
    Explore(explore::ExploreArgs),
    /// What supports a node or relationship: its source, plugin and times, with unknowns stated and secrets masked.
    Evidence(evidence::EvidenceArgs),
    /// Link records of different sources that hold the same value, such as one address two sources report. A rule is written once and applied after every sync.
    Link {
        #[command(subcommand)]
        command: link::LinkCommand,
    },
    /// Keep a graph's records in a file, and say what changed between two. A record is only called removed when its source was read completely.
    Snapshot {
        #[command(subcommand)]
        command: snapshot::SnapshotCommand,
    },
    /// What a graph's labels and relationship types mean: concepts, synonyms, coverage of a question, and how concepts connect.
    Ontology {
        #[command(subcommand)]
        command: ontology::OntologyCommand,
    },
}

#[derive(Subcommand)]
enum PageCommand {
    /// Write a first page for an investigation report, to work on from.
    New(page::NewArgs),
    /// Validate a page and run every query read-only.
    Check(page::CheckArgs),
    /// Review threads on a page's blocks: list, reply, resolve.
    Comments(page::CommentsArgs),
    /// Tell the running window where you are about to edit a page.
    Presence(page::PresenceArgs),
}

#[derive(Subcommand)]
enum InvestigateCommand {
    /// `save` and `reopen`: a walk, path and query kept in a file, with any change in the graph flagged.
    #[command(flatten)]
    Investigation(investigation::InvestigationCommand),
    /// Investigation templates: a question asked the same way each time, read-only and within caps, with the records behind each finding.
    Template {
        #[command(subcommand)]
        command: template::TemplateCommand,
    },
    /// A kept template run: verify it, export it for a person to read, and make the run again.
    Report {
        #[command(subcommand)]
        command: report::ReportCommand,
    },
}

#[derive(Subcommand)]
enum PluginCommand {
    /// Built-in and installed plugins.
    List,
    /// A plugin's configuration fields, permissions and output types.
    Describe { id: String },
    /// Plugins the marketplaces offer, with what is installed here and whether a newer version is listed.
    Search {
        /// Words to look for in a plugin's ID, name or description.
        query: Option<String>,
        /// Look in this marketplace only.
        #[arg(long)]
        marketplace: Option<String>,
    },
    /// Install a plugin by name from a marketplace (`sql`, or `sql@official`), or from a local directory or .zip containing khonsu-plugin.json. It is third-party code, and is not sandboxed.
    Install {
        /// A plugin ID, `id@marketplace`, a directory or a .zip.
        plugin: String,
        /// Approve the permissions the plugin declares (required to sync with it).
        #[arg(long)]
        yes: bool,
    },
    /// Bring plugins installed from a marketplace up to the version it lists now. An updated plugin needs approval again.
    Update {
        /// One plugin; without it, every plugin that came from a marketplace.
        id: Option<String>,
        /// Say what would change, and install nothing.
        #[arg(long)]
        dry_run: bool,
        /// Approve each updated plugin as it then is.
        #[arg(long)]
        yes: bool,
    },
    /// Pack a plugin folder as `<id>-<version>-<target>.zip`, with its SHA-256, ready to hand over or to list.
    Pack(marketplace::PackArgs),
    /// Pack a plugin into a marketplace folder and list it in that folder's marketplace.json.
    Publish(marketplace::PublishArgs),
    /// Approve an installed plugin as it is now, after reading what it declares. It is not sandboxed: it runs with your access.
    Approve { id: String },
    /// Remove an installed plugin.
    Uninstall { id: String },
    /// Run an analysis a plugin offers over a graph: each finding with the rule, records and fields behind it, what is assumed and what is unknown.
    Analyze(plugin_analysis::AnalyzeArgs),
    /// Sync a configured source into its graph (or preview with --dry-run).
    /// Through the window when it has the graph open. Progress lines go to
    /// stderr; stdout is the one JSON report.
    Sync {
        /// Source ID (see `khonsu source list`).
        #[arg(long)]
        source: String,
        /// The graph, as other commands take it: it must be the one the
        /// source writes to, which `source add --db` set.
        #[arg(long, short = 'd')]
        db: Option<PathBuf>,
        /// No progress lines on stderr.
        #[arg(long, short = 'q')]
        quiet: bool,
        /// Pull only changes since the last sync, when the plugin supports it.
        #[arg(long)]
        incremental: bool,
        /// Add and update only: remove nothing the source no longer has. For
        /// files that hold only what is new since the last sync.
        #[arg(long)]
        append: bool,
        /// Count and sample records without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Where plugins are found: list, add and remove marketplaces.
    Marketplace {
        #[command(subcommand)]
        command: marketplace::MarketplaceCommand,
    },
}

#[derive(Subcommand)]
enum SourceCommand {
    List,
    /// Add a source. Fields the plugin marks secret go to the system keychain.
    Add {
        #[command(flatten)]
        db: DbArg,
        #[arg(long)]
        plugin: String,
        #[arg(long)]
        name: String,
        /// Configuration `key=value`; value is parsed as JSON when it can be.
        #[arg(long = "config", short = 'c')]
        config: Vec<String>,
        /// Test the connection before saving.
        #[arg(long)]
        test: bool,
    },
    Remove { id: String },
}

#[derive(Debug)]
struct CliError {
    kind: String,
    message: String,
    /// Boxed so that `Result<_, CliError>` stays small on the success path.
    detail: Box<Value>,
    /// Exit status: 1 for failures, 2 for a spec or argument mistake, 4 for
    /// something only a person may do (`approval::NEEDS_CONFIRMATION`).
    code: u8,
}

impl CliError {
    fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            detail: Box::new(Value::Null),
            code: 1,
        }
    }

    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            ..Self::new("usage", message)
        }
    }
}

impl From<OpenError> for CliError {
    fn from(err: OpenError) -> Self {
        let kind = match &err {
            OpenError::Locked(_) => "locked",
            OpenError::NotAGraph(_) | OpenError::Missing(_) => "not_a_graph",
            OpenError::NotEmpty(_) => "not_empty",
            OpenError::OldFormat(_) => "old_format",
            _ => "open",
        };
        let detail = match &err {
            OpenError::Locked(Some(owner)) => json!({ "owner": owner }),
            OpenError::Engine { hint: Some(hint), .. } => json!({ "hint": hint }),
            _ => Value::Null,
        };
        Self {
            kind: kind.into(),
            message: err.to_string(),
            detail: Box::new(detail),
            code: 1,
        }
    }
}

impl From<QueryError> for CliError {
    fn from(err: QueryError) -> Self {
        Self {
            kind: err.kind.clone(),
            message: err.message.clone(),
            detail: Box::new(json!({ "line": err.line, "column": err.column })),
            code: 1,
        }
    }
}

impl From<plugin::PluginError> for CliError {
    fn from(err: plugin::PluginError) -> Self {
        let detail = match &err {
            plugin::PluginError::NotApproved { permissions, reason, .. } => json!({ "permissions": permissions, "reason": reason }),
            _ => Value::Null,
        };
        Self {
            kind: "plugin".into(),
            message: err.to_string(),
            detail: Box::new(detail),
            code: 1,
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(err: std::io::Error) -> Self {
        Self::new("io", err.to_string())
    }
}

fn resolve_db(arg: &DbArg) -> Result<PathBuf, CliError> {
    arg.db
        .clone()
        .or_else(|| std::env::var_os("KHONSU_DB").map(PathBuf::from))
        .or_else(|| settings::Settings::load().last_opened)
        .ok_or_else(|| CliError::usage("no graph given: pass --db <dir> or set KHONSU_DB"))
}

/// Why `key` is not a field of the plugin, and where it may belong: a field
/// named like it (`label_column` → `node_label_column`), or a JSON field whose
/// help names it as one of its keys (CSV's `nodes`); then every field there is.
fn unknown_field(plugin: &str, key: &str, fields: &[khonsu_core::protocol::ConfigField]) -> String {
    let mut message = format!("{plugin} has no config field {key:?}.");
    let quoted = format!("\"{key}\"");
    for field in fields {
        if field.key.ends_with(&format!("_{key}")) || field.key.starts_with(&format!("{key}_")) {
            message.push_str(&format!(" Did you mean {:?}? ({})", field.key, field.help));
        } else if field.kind == FieldKind::Json && field.help.contains(&quoted) {
            message.push_str(&format!(" {key:?} is a key inside each table of {:?}: -c '{}=[{{...}}]'.", field.key, field.key));
        }
    }
    let keys: Vec<&str> = fields.iter().map(|f| f.key.as_str()).collect();
    message.push_str(&format!(" Fields: {}; see `khonsu plugin describe {plugin}`.", keys.join(", ")));
    message
}

fn read_text(text: &QueryText) -> Result<(Language, String), CliError> {
    match (&text.cypher, &text.sql, &text.file) {
        (Some(q), _, _) => Ok((Language::Cypher, q.clone())),
        (_, Some(q), _) => Ok((Language::Sql, q.clone())),
        (_, _, Some(path)) => {
            let mut body = String::new();
            if path.as_os_str() == "-" {
                std::io::stdin().read_to_string(&mut body)?;
            } else {
                body = std::fs::read_to_string(path)?;
            }
            let is_sql = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql"));
            Ok((if is_sql { Language::Sql } else { Language::Cypher }, body))
        }
        _ => Err(CliError::usage("give a query with --cypher, --sql or --file")),
    }
}

fn key_values(pairs: &[String]) -> Result<Map<String, Value>, CliError> {
    let mut map = Map::new();
    for pair in pairs {
        let (key, value) = pair
            .split_once('=')
            .ok_or_else(|| CliError::usage(format!("expected key=value, got {pair:?}")))?;
        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_string()));
        map.insert(key.trim().trim_start_matches('$').to_string(), value);
    }
    Ok(map)
}

fn execute(command: Command) -> Result<Value, CliError> {
    match command {
        Command::Query {
            db,
            text,
            params,
            max_rows,
            write,
            semantic,
            validate_only,
            ontology: library_paths,
        } => {
            let path = resolve_db(&db)?;
            let (language, text) = read_text(&text)?;
            let params = key_values(&params)?;
            // In the ontology's words, or checked first: the statement that
            // runs is the one the check passed.
            let mut checked = None;
            let text = if semantic || validate_only {
                if language != Language::Cypher {
                    return Err(CliError::usage("--semantic and --validate-only read Cypher"));
                }
                let (text, report) = ontology::prepare(&path, &text, semantic, &library_paths)?;
                if validate_only {
                    return Ok(report);
                }
                checked = Some(report);
                text
            } else {
                text
            };
            let with_check = |mut value: Value| {
                if let Some(report) = &checked {
                    value["semantic"] = report.clone();
                }
                value
            };
            let mode = if write { AccessMode::ReadWrite } else { AccessMode::ReadOnly };
            // Only a statement that writes goes in the log of writes by hand.
            let logged = write && khonsu_page::model::writing_keyword(language, &text).is_some();
            let log = |via: &str| {
                if logged {
                    let entry = khonsu_core::audit::Write::new(&path, language, &text, &params, khonsu_page::presence::detected_agent(), via);
                    if let Err(e) = khonsu_core::audit::record(&entry) {
                        // The write happened; say the log missed it, on stderr
                        // so stdout stays the one result.
                        eprintln!("{}", json!({ "warning": "audit", "message": format!("the write was not logged in {}: {e}", khonsu_core::audit::path().display()) }));
                    }
                }
            };
            let mut graph = match Graph::open(&path, mode, PROGRAM) {
                Ok(graph) => graph,
                // The window holds the graph: HawDB leases it to one process,
                // so the query, a write included, goes through the window.
                Err(OpenError::Locked(owner)) => {
                    let answer = page::write_via_window(&path, language, &text, max_rows, write, params.clone())
                        .unwrap_or_else(|| Err(OpenError::Locked(owner).into()));
                    if answer.is_ok() {
                        log("window");
                    }
                    return answer.map(with_check);
                }
                Err(e) => return Err(e.into()),
            };
            let result = graph.run(language, &text, &params, QueryOptions { max_rows }).map_err(|e| {
                let read_only = e.kind == "read_only";
                let mut err = CliError::from(e);
                if read_only {
                    err.message.push_str("; pass --write to change it");
                }
                err
            })?;
            log("cli");
            Ok(with_check(serde_json::to_value(result).expect("result serializes")))
        }
        Command::Schema { db } => {
            let path = resolve_db(&db)?;
            let mut graph = match Graph::open(&path, AccessMode::ReadOnly, PROGRAM) {
                Ok(graph) => graph,
                Err(OpenError::Locked(owner)) => {
                    return page::schema_via_window(&path).unwrap_or_else(|| Err(OpenError::Locked(owner).into()));
                }
                Err(e) => return Err(e.into()),
            };
            Ok(serde_json::to_value(graph.schema()?).expect("schema serializes"))
        }
        Command::Open(args) => page::open(args),
        Command::Graph { command } => run_graph(command),
        Command::Page { command } => match command {
            PageCommand::New(args) => page::new(args),
            PageCommand::Check(args) => page::check(args),
            PageCommand::Comments(args) => page::comments(args),
            PageCommand::Presence(args) => page::presence(args),
        },
        Command::Plugin { command } => run_plugin(command),
        Command::Source { command } => run_source(command),
        Command::Investigate { command } => match command {
            InvestigateCommand::Investigation(command) => investigation::investigation(command),
            InvestigateCommand::Template { command } => template::template(command),
            InvestigateCommand::Report { command } => report::report(command),
        },
    }
}

fn run_graph(command: GraphCommand) -> Result<Value, CliError> {
    match command {
        GraphCommand::Explain { db, text } => {
            let path = resolve_db(&db)?;
            let (language, text) = read_text(&text)?;
            let mut graph = match Graph::open(&path, AccessMode::ReadOnly, PROGRAM) {
                Ok(graph) => graph,
                Err(OpenError::Locked(owner)) => {
                    return page::explain_via_window(&path, language, &text).unwrap_or_else(|| Err(OpenError::Locked(owner).into()));
                }
                Err(e) => return Err(e.into()),
            };
            Ok(json!({ "plan": graph.explain(language, &text)? }))
        }
        GraphCommand::Init { path } => {
            let graph = Graph::create(&path, PROGRAM)?;
            Ok(json!({ "created": graph.path() }))
        }
        GraphCommand::Rebuild { db, quiet } => {
            let path = resolve_db(&db)?;
            let cancel = AtomicBool::new(false);
            let report = khonsu_core::rebuild::rebuild(&path, PROGRAM, &cancel, |source, event| {
                if quiet {
                    return;
                }
                if let Ok(mut line) = serde_json::to_value(&event) {
                    line["source"] = json!(source.id);
                    eprintln!("{line}");
                }
            })
            .map_err(|e| {
                let kind = match &e {
                    khonsu_core::rebuild::RebuildError::NotOld(_) => "not_old",
                    khonsu_core::rebuild::RebuildError::NoSources(_) => "no_sources",
                    khonsu_core::rebuild::RebuildError::MissingPlugins { .. } => "missing_plugin",
                    khonsu_core::rebuild::RebuildError::Backup { .. } => "io",
                    khonsu_core::rebuild::RebuildError::Open(_) => "open",
                };
                CliError::new(kind, e.to_string())
            })?;
            Ok(serde_json::to_value(report).expect("report serializes"))
        }
        GraphCommand::Link { command } => link::link(command),
        GraphCommand::Analyze(args) => analyze::analyze(args),
        GraphCommand::Explore(args) => explore::explore(args),
        GraphCommand::Evidence(args) => evidence::evidence(args),
        GraphCommand::Snapshot { command } => snapshot::snapshot(command),
        GraphCommand::Ontology { command } => ontology::ontology(command),
    }
}

fn run_plugin(command: PluginCommand) -> Result<Value, CliError> {
    match command {
        PluginCommand::List => {
            let plugins: Vec<Value> = plugin::list()
                .into_iter()
                .map(|p| {
                    let approval = plugin::approval_state(&p);
                    let approved = approval == plugin::ApprovalState::Approved;
                    json!({
                        "id": p.manifest.id,
                        "name": p.manifest.name,
                        "version": p.manifest.version,
                        "builtin": p.builtin,
                        "approved": approved,
                        "approval": approval,
                        "sandboxed": false,
                        "description": p.manifest.description,
                        "permissions": p.manifest.permissions,
                        "dir": p.dir,
                    })
                })
                .collect();
            Ok(json!({ "plugins": plugins }))
        }
        PluginCommand::Describe { id } => {
            let info = plugin::find(&id)?;
            Ok(serde_json::to_value(plugin::describe(&info)?).expect("describe serializes"))
        }
        PluginCommand::Search { query, marketplace } => marketplace::search(query.as_deref(), marketplace.as_deref()),
        PluginCommand::Update { id, dry_run, yes } => marketplace::update(id.as_deref(), dry_run, yes),
        PluginCommand::Pack(args) => marketplace::pack(args),
        PluginCommand::Publish(args) => marketplace::publish(args),
        PluginCommand::Install { plugin: what, yes } => {
            // A folder or archive here; otherwise a name to look up.
            if !std::path::Path::new(&what).exists() {
                return marketplace::install(&what, yes);
            }
            let agent = approval::approving_agent().filter(|_| yes);
            let info = plugin::install(std::path::Path::new(&what))?;
            let _ = khonsu_core::marketplace::forget_origin(info.id());
            let approve = yes && agent.is_none();
            if approve {
                plugin::approve(&info)?;
            }
            let out = json!({
                "installed": info.manifest.id,
                "version": info.manifest.version,
                "dir": info.dir,
                "permissions": info.manifest.permissions,
                "approved": approve,
                "sandboxed": false,
                "note": marketplace::approval_note(&info.manifest.id, approve),
            });
            match agent {
                Some(agent) => Err(approval::refusal(&agent, &[&info.manifest.id], out)),
                None => Ok(out),
            }
        }
        PluginCommand::Approve { id } => {
            let info = plugin::find(&id)?;
            if info.builtin {
                return Err(CliError::usage(format!("{id} is built in and needs no approval")));
            }
            if let Some(agent) = approval::approving_agent() {
                return Err(approval::refusal(&agent, &[&info.manifest.id], Value::Null));
            }
            plugin::approve(&info)?;
            Ok(json!({
                "approved": info.manifest.id,
                "version": info.manifest.version,
                "permissions": info.manifest.permissions,
                "identity": plugin::identity(&info)?,
                "sandboxed": false,
                "note": NOT_ENFORCED,
            }))
        }
        PluginCommand::Analyze(args) => plugin_analysis::analyze(args),
        PluginCommand::Marketplace { command } => marketplace::run(command),
        PluginCommand::Uninstall { id } => {
            plugin::uninstall(&id)?;
            Ok(json!({ "uninstalled": id }))
        }
        PluginCommand::Sync {
            source,
            db,
            quiet,
            incremental,
            append,
            dry_run,
        } => {
            let source = settings::load_sources()
                .into_iter()
                .find(|s| s.id == source)
                .ok_or_else(|| CliError::new("not_found", format!("no source {source:?}; see `khonsu source list`")))?;
            if let Some(db) = db.or_else(|| std::env::var_os("KHONSU_DB").map(PathBuf::from)) {
                if khonsu_core::normalize_path(&db) != khonsu_core::normalize_path(&source.graph) {
                    return Err(CliError::usage(format!(
                        "source {:?} writes to {}, not {}; add a source for that graph with `khonsu source add --db`",
                        source.id,
                        source.graph.display(),
                        db.display()
                    )));
                }
            }
            let mode = if incremental { SyncMode::Incremental } else { SyncMode::Full };
            let cancel = AtomicBool::new(false);
            let progress = |event: SyncEvent| {
                // Progress goes to stderr so stdout stays one JSON document.
                if quiet {
                    return;
                }
                if let Ok(line) = serde_json::to_string(&event) {
                    eprintln!("{line}");
                }
            };
            if dry_run {
                let info = plugin::find(&source.plugin)?;
                // Before the keychain is read for it.
                plugin::require_approved(&info)?;
                let request = plugin::request_for(&source, mode)?;
                let preview = plugin::preview(&info, &request, &cancel, progress)?;
                return Ok(json!({ "dry_run": true, "preview": preview }));
            }
            let mut graph = match Graph::open(&source.graph, AccessMode::ReadWrite, PROGRAM) {
                Ok(graph) => graph,
                // The window holds the graph: it syncs, and reruns what it shows.
                Err(OpenError::Locked(owner)) => {
                    return page::sync_via_window(&source, incremental, append, quiet).unwrap_or_else(|| Err(OpenError::Locked(owner).into()));
                }
                Err(e) => return Err(e.into()),
            };
            let report = plugin::sync_source_with(&mut graph, &source, mode, append, &cancel, progress)?;
            Ok(serde_json::to_value(report).expect("report serializes"))
        }
    }
}

fn run_source(command: SourceCommand) -> Result<Value, CliError> {
    match command {
        SourceCommand::List => Ok(json!({ "sources": settings::load_sources() })),
        SourceCommand::Add {
            db,
            plugin: plugin_id,
            name,
            config,
            test,
        } => {
            let graph = resolve_db(&db)?;
            // Before a secret goes to the keychain for a source that then
            // can't be saved.
            settings::try_load_sources()?;
            // Otherwise the mistake only shows at the first sync.
            if !graph.exists() {
                return Err(OpenError::Missing(graph).into());
            }
            if !khonsu_core::engine::is_graph_dir(&graph) {
                return Err(OpenError::NotAGraph(graph).into());
            }
            let info = plugin::find(&plugin_id)?;
            // Describing and testing run the plugin, and a test hands it the
            // secrets: neither happens for a plugin not approved as it is now.
            plugin::require_approved(&info)?;
            let describe = plugin::describe(&info)?;
            let values = key_values(&config)?;
            let id = settings::new_source_id(&name);
            let mut plain = Map::new();
            let mut secret_keys = Vec::new();
            for (key, value) in values {
                let field = describe.config.iter().find(|f| f.key == key);
                match field {
                    None => return Err(CliError::usage(unknown_field(&plugin_id, &key, &describe.config))),
                    Some(f) if f.secret => {
                        let text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
                        secrets::set(&id, &key, &text).map_err(|e| CliError::new("keychain", e))?;
                        secret_keys.push(key);
                    }
                    Some(f) if f.kind == FieldKind::File => {
                        // Store absolute paths so syncs work from any directory.
                        let text = value.as_str().unwrap_or_default();
                        let abs = std::path::absolute(text).unwrap_or_else(|_| PathBuf::from(text));
                        plain.insert(key, Value::String(abs.display().to_string()));
                    }
                    Some(_) => {
                        plain.insert(key, value);
                    }
                }
            }
            for field in describe.config.iter().filter(|f| f.required) {
                if !plain.contains_key(&field.key) && !secret_keys.contains(&field.key) {
                    return Err(CliError::usage(format!("missing required config {:?}", field.key)));
                }
            }
            let source = Source {
                id: id.clone(),
                name,
                plugin: plugin_id,
                graph: normalize_path(&graph),
                config: plain,
                secret_keys,
                cursor: None,
                patterns: Vec::new(),
                last_sync: None,
                runs: Vec::new(),
            };
            let mut tested = Value::Null;
            if test {
                let (ok, message) = plugin::test(&info, &plugin::request_for(&source, SyncMode::Full)?)?;
                if !ok {
                    for key in &source.secret_keys {
                        let _ = secrets::delete(&id, key);
                    }
                    return Err(CliError::new("test_failed", message));
                }
                tested = json!({ "ok": ok, "message": message });
            }
            settings::upsert_source(source.clone())?;
            Ok(json!({ "added": source, "test": tested }))
        }
        SourceCommand::Remove { id } => {
            let sources = settings::load_sources();
            let source = sources
                .iter()
                .find(|s| s.id == id)
                .ok_or_else(|| CliError::new("not_found", format!("no source {id:?}")))?;
            for key in &source.secret_keys {
                let _ = secrets::delete(&id, key);
            }
            settings::remove_source(&id)?;
            Ok(json!({ "removed": id }))
        }
    }
}

fn print(value: &Value, pretty: bool) {
    let text = if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    };
    println!("{}", text.expect("JSON serializes"));
}

/// Run one command line, `args` without the program name, and return the
/// process exit code. Help and usage mistakes print clap's text, as a
/// standalone program would.
pub fn run<I>(args: I) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    let cli = match Cli::try_parse_from(std::iter::once(OsString::from("khonsu")).chain(args)) {
        Ok(cli) => cli,
        Err(err) => {
            let _ = err.print();
            return err.exit_code();
        }
    };
    match execute(cli.command) {
        Ok(value) => {
            print(&value, cli.pretty);
            // A rebuild runs once: a source missing from it must not look
            // like success to a script.
            let left_out = value.get("failed").and_then(Value::as_array).is_some_and(|failed| !failed.is_empty());
            i32::from(left_out)
        }
        Err(err) => {
            let mut error = json!({ "kind": err.kind, "message": err.message });
            if !err.detail.is_null() {
                error["detail"] = *err.detail;
            }
            print(&json!({ "error": error }), cli.pretty);
            i32::from(err.code.max(1))
        }
    }
}
