//! `.page` commands and the window link: check, comments, presence, open.
//! After DuckLocal's commands of the same names.

use std::path::{Path, PathBuf};

use clap::Args;
use khonsu_core::{normalize_path, AccessMode, Graph, Language, OpenError};
use khonsu_page::comments::{self, Author};
use khonsu_page::presence::{self, Activity};
use khonsu_page::remote::{self, CheckRequest, Message, OpenRequest, QueryRequest, StateRequest, SyncRequest};
use serde_json::{json, Value};

use crate::{resolve_db, CliError, DbArg, PROGRAM};

#[derive(Args)]
pub struct CheckArgs {
    /// The .page file to check.
    pub file: PathBuf,
    #[command(flatten)]
    pub db: DbArg,
    /// One line on success instead of the full report.
    #[arg(long)]
    pub summary: bool,
}

#[derive(Args)]
pub struct NewArgs {
    /// The investigation report to start the page from.
    pub report: PathBuf,
    /// Where to write it; default beside the report, named after it.
    #[arg(long, short)]
    pub output: Option<PathBuf>,
}

#[derive(Args)]
pub struct CommentsArgs {
    /// The .page file the comments are on.
    pub file: PathBuf,
    /// Include resolved threads.
    #[arg(long)]
    pub all: bool,
    /// Answer a thread.
    #[arg(long, value_name = "ID")]
    pub reply: Option<String>,
    /// What the comment says (with --reply or --add).
    #[arg(long)]
    pub text: Option<String>,
    /// Resolve a thread; with --reply, resolve the one replied to.
    #[arg(long, value_name = "ID", num_args = 0..=1, default_missing_value = "")]
    pub resolve: Option<String>,
    /// Reopen a resolved thread.
    #[arg(long, value_name = "ID")]
    pub reopen: Option<String>,
    /// Start a thread on a block.
    #[arg(long, value_name = "BLOCK")]
    pub add: Option<String>,
}

#[derive(Args)]
pub struct PresenceArgs {
    /// The .page file being worked on.
    pub file: PathBuf,
    /// editing, reading, or idle (done).
    #[arg(long)]
    pub doing: String,
    /// Blocks, comma-separated; with editing, blocks about to be added may be named.
    #[arg(long, value_delimiter = ',')]
    pub block: Vec<String>,
    /// The name shown; default KHONSU_AGENT, else the agent the environment names.
    #[arg(long)]
    pub agent: Option<String>,
}

#[derive(Args)]
pub struct OpenArgs {
    /// Graph directories and .page files to open in the window.
    pub paths: Vec<PathBuf>,
    /// A Cypher query to show in a tab of its own.
    #[arg(long, conflicts_with = "sql")]
    pub cypher: Option<String>,
    /// A SQL query to show in a tab of its own.
    #[arg(long)]
    pub sql: Option<String>,
    /// Run the query in the window once shown.
    #[arg(long)]
    pub run: bool,
    /// Read what the window shows instead of opening anything; with a .page
    /// path, only the tabs showing it.
    #[arg(long)]
    pub state: bool,
    /// With --state, only the tab the person is looking at.
    #[arg(long)]
    pub active: bool,
    /// Do not start a window when none is running.
    #[arg(long)]
    pub no_launch: bool,
}

fn absolute(path: &Path) -> String {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).display().to_string()
}

fn window_answer(answer: Option<Result<Value, String>>) -> Result<Value, CliError> {
    match answer {
        None => Err(CliError::new("not_running", "no KhonsuGraph window is running")),
        Some(Err(message)) => Err(CliError::new("window", message)),
        Some(Ok(value)) => match value.get("error") {
            Some(error) => Err(CliError {
                kind: error["kind"].as_str().unwrap_or("window").to_string(),
                message: error["message"].as_str().unwrap_or_default().to_string(),
                detail: Box::new(error.get("detail").cloned().unwrap_or(Value::Null)),
                code: error["code"].as_u64().unwrap_or(1) as u8,
            }),
            None => Ok(value),
        },
    }
}

/// `khonsu page check`: on the graph directly, or through the window when the
/// window has the graph open.
pub fn check(args: CheckArgs) -> Result<Value, CliError> {
    let db = resolve_db(&args.db)?;
    if !args.file.is_file() {
        return Err(CliError::new("io", format!("{}: no such file", args.file.display())));
    }
    match Graph::open(&db, AccessMode::ReadOnly, PROGRAM) {
        Ok(mut graph) => khonsu_page::check::check_file(&args.file, &mut graph, args.summary).map_err(|e| CliError {
            kind: e.kind.to_string(),
            code: e.exit_code(),
            message: e.message,
            detail: Box::new(Value::Null),
        }),
        Err(OpenError::Locked(owner)) => {
            let answer = remote::request(&Message::Check(CheckRequest {
                graph: normalize_path(&db).display().to_string(),
                path: absolute(&args.file),
                summary: args.summary,
            }));
            match answer {
                None => Err(OpenError::Locked(owner).into()),
                other => window_answer(other),
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// `khonsu page new`: a first page for a report. Never over a file that is there.
pub fn new(args: NewArgs) -> Result<Value, CliError> {
    let failed = |message: String| CliError::new("io", message);
    let report = khonsu_core::report::Report::load(&args.report).map_err(|e| CliError::new(e.kind, e.message))?;
    let output = args.output.unwrap_or_else(|| {
        let name = args.report.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stem = name.strip_suffix(".json").unwrap_or(&name);
        args.report.with_file_name(format!("{}.page", stem.strip_suffix(".report").unwrap_or(stem)))
    });
    if output.extension().is_none_or(|e| !e.eq_ignore_ascii_case("page")) {
        return Err(CliError::usage("--output names a .page file"));
    }
    // The page names its report from its own folder, wherever both are opened.
    let folder = normalize_path(output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    let file = normalize_path(&args.report);
    let Ok(inside) = file.strip_prefix(&folder) else {
        return Err(CliError::usage("a page reads its report from its own folder down: write it beside the report"));
    };
    let inside: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
    let page = khonsu_page::report::draft(&report, &inside.join("/"));
    let text = serde_json::to_string_pretty(&page).map_err(|e| failed(e.to_string()))? + "\n";
    let mut created = std::fs::File::create_new(&output).map_err(|e| failed(format!("{}: {e}", output.display())))?;
    std::io::Write::write_all(&mut created, text.as_bytes()).map_err(|e| failed(format!("{}: {e}", output.display())))?;
    Ok(json!({"file": output.display().to_string(), "report": args.report.display().to_string(), "findings": report.run.findings.len()}))
}

/// A query on the window's graph, for when the window holds the lease.
pub fn query_via_window(db: &Path, language: Language, text: &str, max_rows: usize) -> Option<Result<Value, CliError>> {
    write_via_window(db, language, text, max_rows, false, serde_json::Map::new())
}

/// A query on the window's graph, a write included with `write` (when the
/// window opened the graph for writing), with its parameters.
pub fn write_via_window(
    db: &Path,
    language: Language,
    text: &str,
    max_rows: usize,
    write: bool,
    params: serde_json::Map<String, Value>,
) -> Option<Result<Value, CliError>> {
    via_window(Message::Query(QueryRequest {
        graph: normalize_path(db).display().to_string(),
        language,
        text: text.to_string(),
        max_rows,
        write,
        params,
    }))
}

pub fn schema_via_window(db: &Path) -> Option<Result<Value, CliError>> {
    via_window(Message::Schema(remote::GraphRequest {
        graph: normalize_path(db).display().to_string(),
    }))
}

pub fn explain_via_window(db: &Path, language: Language, text: &str) -> Option<Result<Value, CliError>> {
    via_window(Message::Explain(QueryRequest {
        graph: normalize_path(db).display().to_string(),
        language,
        text: text.to_string(),
        max_rows: 0,
        write: false,
        params: serde_json::Map::new(),
    }))
}

/// Ask the window holding the graph; `None` when none runs. The answer says
/// it came `via_window`.
fn via_window(message: Message) -> Option<Result<Value, CliError>> {
    let answer = remote::request(&message)?;
    Some(window_answer(Some(answer)).map(|mut value| {
        value["via_window"] = json!(true);
        value
    }))
}

/// A sync into the window's graph, for when the window holds the lease. `None`
/// when no window is running. The plugin's progress stays in the window.
pub fn sync_via_window(source: &khonsu_core::settings::Source, incremental: bool, append: bool, quiet: bool) -> Option<Result<Value, CliError>> {
    if !remote::window_running() {
        return None;
    }
    if !quiet {
        eprintln!("{}", json!({"kind": "progress", "message": "the KhonsuGraph window has the graph open; syncing there"}));
    }
    let answer = remote::request(&Message::Sync(SyncRequest {
        graph: normalize_path(&source.graph).display().to_string(),
        source: source.id.clone(),
        incremental,
        append,
    }))?;
    Some(window_answer(Some(answer)).map(|mut value| {
        value["via_window"] = json!(true);
        value
    }))
}

pub fn comments(args: CommentsArgs) -> Result<Value, CliError> {
    let file = &args.file;
    if !file.is_file() {
        return Err(CliError::new("io", format!("{}: no such file", file.display())));
    }
    let need_text = || {
        args.text
            .clone()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| CliError::usage("Missing --text: what the comment says"))
    };
    let failed = |message: String| {
        if message.starts_with("No comment thread") {
            CliError::usage(format!("{message}; list the threads with `khonsu page comments {} --all`", file.display()))
        } else {
            CliError::new("io", message)
        }
    };
    let resolve_id = args.resolve.clone().filter(|id| !id.is_empty());
    let resolve = args.resolve.is_some();

    let changed = if let Some(id) = &args.reply {
        let text = need_text()?;
        let (_, all) = comments::update(file, |c| {
            c.reply(id, Author::Agent, &text)?;
            if resolve {
                c.set_resolved(id, true)?;
            }
            Ok(())
        })
        .map_err(failed)?;
        Some((id.clone(), all))
    } else if resolve {
        let id = resolve_id.ok_or_else(|| CliError::usage("Name the thread to resolve: --resolve ID"))?;
        let (_, all) = comments::update(file, |c| c.set_resolved(&id, true)).map_err(failed)?;
        Some((id, all))
    } else if let Some(id) = &args.reopen {
        let (_, all) = comments::update(file, |c| c.set_resolved(id, false)).map_err(failed)?;
        Some((id.clone(), all))
    } else if let Some(block) = &args.add {
        let text = need_text()?;
        let (id, all) = comments::update(file, |c| Ok(c.add(block, Author::Agent, &text))).map_err(failed)?;
        Some((id, all))
    } else {
        if args.text.is_some() {
            return Err(CliError::usage("--text goes with --reply or --add"));
        }
        None
    };

    let source = std::fs::read_to_string(file).unwrap_or_default();
    Ok(match changed {
        Some((id, all)) => {
            let thread = all.threads.iter().find(|t| t.id == id);
            json!({ "thread": thread.map(|t| comments::describe(&source, t)) })
        }
        None => {
            let all = comments::load(file).map_err(|e| CliError::new("io", e))?;
            json!({
                "file": file.display().to_string(),
                "comments_file": comments::path_for(file).display().to_string(),
                "open": all.threads.iter().filter(|t| !t.resolved).count(),
                "threads": all.threads.iter().filter(|t| args.all || !t.resolved).map(|t| comments::describe(&source, t)).collect::<Vec<_>>(),
            })
        }
    })
}

pub fn presence(args: PresenceArgs) -> Result<Value, CliError> {
    let activity = Activity::parse(&args.doing)
        .ok_or_else(|| CliError::usage(format!("--doing {:?}: say reading, editing or idle", args.doing)))?;
    let source = std::fs::read_to_string(&args.file).map_err(|e| CliError::new("io", e.to_string()))?;
    // A block the spec does not have would mark nothing; editing may name a
    // block about to be added.
    if !args.block.is_empty() && activity != Activity::Editing {
        let known = comments::block_names(&source);
        if let Some(missing) = args.block.iter().find(|block| !known.contains(block)) {
            return Err(CliError::usage(format!(
                "{}: no block named {missing:?}; blocks: {}",
                args.file.display(),
                known.join(", ")
            )));
        }
    }
    let delivered = presence::announce_as(&args.file, activity, args.block, args.agent.unwrap_or_else(presence::agent_name));
    Ok(json!({ "delivered": delivered }))
}

/// The desktop app, to start when no window runs: the program `nsh package`
/// names after the app, beside this one by its real path (`khonsu` on the
/// PATH is a link). `None` when only the command line is here, as in a cargo
/// build.
fn app_executable() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    app_beside(&exe.canonicalize().unwrap_or(exe))
}

fn app_beside(khonsu: &Path) -> Option<PathBuf> {
    ["KhonsuGraph", "khonsugraph"]
        .into_iter()
        .map(|name| khonsu.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|app| app.is_file())
}

pub fn open(args: OpenArgs) -> Result<Value, CliError> {
    if args.state {
        let path = args.paths.first().map(|p| absolute(p));
        return window_answer(remote::request(&Message::State(StateRequest { path, active: args.active })));
    }
    let (language, text) = match (args.cypher, args.sql) {
        (Some(text), _) => (Some(Language::Cypher), Some(text)),
        (_, Some(text)) => (Some(Language::Sql), Some(text)),
        _ => (None, None),
    };
    if args.paths.is_empty() && text.is_none() {
        return Err(CliError::usage("Name a graph, .page or .investigation file to open, or a query with --cypher or --sql"));
    }
    for path in &args.paths {
        if !path.exists() {
            return Err(CliError::new("io", format!("{}: no such file or directory", path.display())));
        }
    }
    let request = Message::Open(OpenRequest {
        paths: args.paths.iter().map(|p| absolute(p)).collect(),
        text,
        language,
        title: None,
        run: args.run,
    });
    if !remote::window_running() {
        if args.no_launch {
            return Err(CliError::new("not_running", "no KhonsuGraph window is running"));
        }
        let app = app_executable().ok_or_else(|| CliError::new("not_running", "no KhonsuGraph window is running, and the app was not found beside khonsu"))?;
        // Detached from this command's streams: the window's log lines would
        // land in the JSON an agent is reading.
        std::process::Command::new(&app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| CliError::new("launch", format!("{}: {e}", app.display())))?;
        // Wait for the window to start listening.
        let started = std::time::Instant::now();
        while !remote::window_running() {
            if started.elapsed() > std::time::Duration::from_secs(20) {
                return Err(CliError::new("launch", "the window did not start within 20 s"));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    window_answer(remote::request(&request))
}

#[cfg(test)]
mod tests {
    #[test]
    fn absolute_paths_stay_absolute() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(super::absolute(&here), here.display().to_string());
    }

    #[test]
    fn the_app_is_the_one_beside_khonsu_and_never_khonsu_itself() {
        let dir = tempfile::tempdir().unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let khonsu = dir.path().join(format!("khonsu{suffix}"));
        std::fs::write(&khonsu, "").unwrap();
        assert_eq!(super::app_beside(&khonsu), None);
        let app = dir.path().join(format!("KhonsuGraph{suffix}"));
        std::fs::write(&app, "").unwrap();
        assert_eq!(super::app_beside(&khonsu), Some(app));
    }
}
