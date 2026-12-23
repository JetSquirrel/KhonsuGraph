//! `page.*` methods (see `lib.rs`): `.page` pages, a file that lays out blocks over queries.
//!
//! Reading, checking, reports and comments live in `khonsu-page`; this module runs a spec on
//! the window's graph and prepares what each panel draws (`run`, `prepare`), watches its files
//! (`watch`), and tells the source editor what is wrong. The window draws.
//!
//! Each open page keeps a little here, by its path as the window names it: the stamps its
//! files are watched by.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use khonsu_page::comments::{self, Author, Comments};
use khonsu_page::model;
use serde_json::{json, Map, Value as Json};

use crate::{arg, error_of, unknown, Reply};

pub mod prepare;
pub mod run;
pub mod watch;

use run::Run;
use watch::{FileStamp, Watch};

/// What an open page keeps between calls.
#[derive(Default)]
struct Board {
    watch: Option<Watch>,
}

static BOARDS: LazyLock<Mutex<HashMap<String, Board>>> = LazyLock::new(Mutex::default);

fn boards() -> MutexGuard<'static, HashMap<String, Board>> {
    BOARDS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn path_arg(args: &Json) -> Result<String, String> {
    arg(args, "path")
}

/// A column's kind as the window names it.
fn kind_name(kind: crate::query::ColumnKind) -> &'static str {
    use crate::query::ColumnKind::*;
    match kind {
        Numeric => "numeric",
        Text => "text",
        Boolean => "boolean",
        Temporal => "temporal",
        Other => "other",
    }
}

/// One run as the window reads it.
fn run_json(path: &Path, run: &Run) -> Json {
    let Some(spec) = &run.spec else {
        return json!({"specError": run.spec_error});
    };
    let results: Map<String, Json> = run
        .results
        .iter()
        .map(|(name, ran)| {
            let result = &ran.result;
            let columns: Vec<Json> = result.columns.iter().map(|column| json!({"name": column.name, "kind": kind_name(column.kind)})).collect();
            (name.clone(), json!({"id": ran.id, "columns": columns, "rows": result.rows, "truncated": result.truncated, "graph": result.graph}))
        })
        .collect();
    json!({
        "specError": null,
        "spec": {
            "title": spec.title,
            "queries": spec.queries.iter().map(|q| json!({"name": q.name, "language": q.language, "text": q.text, "ran": run.ran_as.get(&q.name)})).collect::<Vec<_>>(),
        },
        "root": spec.root,
        "blocks": run.blocks,
        "report": run.report.as_ref().map(|report| match report {
            Ok(report) => json!({"shown": report}),
            Err(error) => json!({"error": error}),
        }),
        "results": results,
        "commentsFile": comments::path_for(path),
    })
}

/// The threads as the window draws them: all of them, and by block in the order a block's card
/// lists them (open ones first, each group oldest first).
fn comments_json(path: &Path, loaded: &Comments) -> Json {
    let mut blocks: Vec<&str> = loaded.threads.iter().map(|thread| thread.block.as_str()).collect();
    blocks.sort();
    blocks.dedup();
    let by_block: Map<String, Json> = blocks.into_iter().map(|block| (block.to_string(), json!(loaded.on_block(block)))).collect();
    json!({"file": comments::path_for(path), "byBlock": by_block})
}

/// A byte offset of `source` as the editor counts: `[line from 0, UTF-16 code units before it]`.
fn position(source: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(source.len());
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &source[..offset];
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    (before.matches('\n').count(), before[line_start..].encode_utf16().count())
}

/// What is wrong with `source` as a page, each with where: text that is not JSON stops at the
/// first, everything else is listed.
fn diagnose(source: &str) -> Vec<Json> {
    let problem = |d: &model::Diagnostic| {
        let (line, column) = position(source, d.at.span.0);
        let (end_line, end_column) = position(source, d.at.span.1);
        json!({"line": line, "column": column, "endLine": end_line, "endColumn": end_column, "message": d.message})
    };
    model::read_partial(source).1.iter().map(problem).collect()
}

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // {path} → {specError} when the spec does not read, parse or validate, otherwise
        // {specError: null, spec: {title, queries: [{name, language, text, ran}]}, root, blocks, report: {shown} | {error} | null,
        // results: {query: {id, columns: [{name, kind}], rows, truncated, graph?}}, commentsFile}.
        // Reads the spec and runs its queries, read-only. A query's `ran` is the statement a semantic
        // query was rewritten into for this graph, null for any other.
        "page.load" => {
            let path = PathBuf::from(path_arg(args)?);
            Ok(run_json(&path, &run::load(&path)))
        }

        // {path} → {text, stamp}: the spec file as it is, for the source view. A file that
        // does not read fails with kind `io`.
        "page.read" => {
            let path = PathBuf::from(path_arg(args)?);
            let text = std::fs::read_to_string(&path).map_err(|e| error_of("io", e))?;
            Ok(json!({"text": text, "stamp": FileStamp::capture(&path).to_json()}))
        }
        // {path, text} → {stamp}: writes the source back. Fails with kind `io`.
        "page.write" => {
            let path = PathBuf::from(path_arg(args)?);
            std::fs::write(&path, arg::<String>(args, "text")?).map_err(|e| error_of("io", e))?;
            Ok(json!({"stamp": FileStamp::capture(&path).to_json()}))
        }
        // {path} → the file's stamp now: `{len, modified}`. Quick: `callSync`.
        "page.stamp" => Ok(FileStamp::capture(Path::new(&path_arg(args)?)).to_json()),
        // {path} → {spec: stamp | null, comments: bool}: stamps the spec and its comments file
        // and says which changed and has settled since the last call. The window calls it every
        // `interval` of `page.watching`. Quick: `callSync`.
        "page.poll" => {
            let key = path_arg(args)?;
            let mut boards = boards();
            let board = boards.entry(key.clone()).or_default();
            let polled = board.watch.get_or_insert_with(|| Watch::new(Path::new(&key))).poll(Instant::now());
            Ok(json!({"spec": polled.spec.map(|stamp| stamp.to_json()), "comments": polled.comments}))
        }
        // {} → {interval}: how often, in milliseconds, to `page.poll`. Quick: `callSync`.
        "page.watching" => Ok(json!({"interval": watch::POLL_INTERVAL.as_millis() as u64})),
        // {path} → null: the page's tab closed; what was kept for it goes.
        "page.close" => {
            boards().remove(&path_arg(args)?);
            Ok(Json::Null)
        }

        // {path} → {file, byBlock: {block: [thread]}}: the review threads in the comments file
        // beside the spec, each block's in the order its card lists them. No file is no threads.
        "page.comments" => {
            let path = PathBuf::from(path_arg(args)?);
            Ok(comments_json(&path, &comments::load(&path)?))
        }
        // {path, block, replying?, text} → as `page.comments`: posts the person's comment on
        // `block`, a reply to thread `replying` or a new thread, straight to the comments file.
        "page.comment" => {
            let path = PathBuf::from(path_arg(args)?);
            let (block, text): (String, String) = (arg(args, "block")?, arg(args, "text")?);
            let replying: Option<String> = arg(args, "replying")?;
            let (_, loaded) = comments::update(&path, |c| match &replying {
                Some(id) => c.reply(id, Author::User, &text),
                None => {
                    c.add(&block, Author::User, &text);
                    Ok(())
                }
            })?;
            Ok(comments_json(&path, &loaded))
        }
        // {path, id, resolved} → as `page.comments`: resolves or reopens a thread.
        "page.resolve" => {
            let path = PathBuf::from(path_arg(args)?);
            let (id, resolved): (String, bool) = (arg(args, "id")?, arg(args, "resolved")?);
            let (_, loaded) = comments::update(&path, |c| c.set_resolved(&id, resolved))?;
            Ok(comments_json(&path, &loaded))
        }

        // {text} → [{line, column, endLine, endColumn, message}]: what is wrong with a source
        // as a spec, before it is saved. Quick: `callSync`.
        "page.diagnose" => Ok(Json::Array(diagnose(&arg::<String>(args, "text")?))),
        _ => unknown(method),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory that removes itself, named for the test that made it.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!("khonsu_page_{label}_{}_{:?}", std::process::id(), std::thread::current().id()));
            std::fs::remove_dir_all(&path).ok();
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, contents: &str) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, contents).unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn a_source_is_read_written_and_stamped() {
        let dir = TempDir::new("source");
        let path = dir.file("board.page", "block \"p\" {}");
        let read = call("page.read", &json!({"path": path})).unwrap();
        assert_eq!(read["text"], "block \"p\" {}");
        assert_eq!(read["stamp"], call("page.stamp", &json!({"path": path})).unwrap());
        assert_eq!(read["stamp"]["len"], 12);

        let written = call("page.write", &json!({"path": path, "text": "block \"p\" { width = 6 }"})).unwrap();
        assert_ne!(written["stamp"], read["stamp"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "block \"p\" { width = 6 }");

        let gone = dir.0.join("gone.page").to_string_lossy().into_owned();
        let error: Json = serde_json::from_str(&call("page.read", &json!({"path": gone})).unwrap_err()).unwrap();
        assert_eq!(error["kind"], "io");
    }

    #[test]
    fn comments_are_posted_answered_and_resolved() {
        let dir = TempDir::new("comments");
        let path = dir.file("board.page", "block \"p\" {}");
        let none = call("page.comments", &json!({"path": path})).unwrap();
        assert_eq!(none["byBlock"], json!({}));
        assert!(none["file"].as_str().unwrap().ends_with("board.page.comments.json"));

        let posted = call("page.comment", &json!({"path": path, "block": "p", "text": "Too wide"})).unwrap();
        let thread = &posted["byBlock"]["p"][0];
        assert_eq!(thread["comments"][0]["author"], "user");
        assert_eq!(thread["comments"][0]["text"], "Too wide");
        let id = thread["id"].as_str().unwrap().to_string();

        let answered = call("page.comment", &json!({"path": path, "block": "p", "replying": id, "text": "Narrower?"})).unwrap();
        assert_eq!(answered["byBlock"]["p"][0]["comments"].as_array().unwrap().len(), 2);
        // A second thread; the first, resolved, then lists after it.
        call("page.comment", &json!({"path": path, "block": "p", "text": "And the title"})).unwrap();
        let resolved = call("page.resolve", &json!({"path": path, "id": id, "resolved": true})).unwrap();
        assert_eq!(resolved["byBlock"]["p"][0]["resolved"], false);
        assert_eq!(resolved["byBlock"]["p"][1]["id"], id.as_str());
        assert_eq!(resolved["byBlock"]["p"][1]["resolved"], true);
        // What the file holds is what was answered.
        assert_eq!(call("page.comments", &json!({"path": path})).unwrap(), resolved);
        assert!(call("page.comment", &json!({"path": path, "block": "p", "replying": "nope", "text": "x"})).is_err());
    }

    #[test]
    fn a_poll_says_when_a_file_has_settled() {
        let dir = TempDir::new("poll");
        let path = dir.file("board.page", "block \"p\" {}");
        let quiet = json!({"spec": null, "comments": false});
        assert_eq!(call("page.poll", &json!({"path": path})).unwrap(), quiet);
        dir.file("board.page", "block \"p\" { width = 6 }");
        assert_eq!(call("page.poll", &json!({"path": path})).unwrap(), quiet, "the change is not the reload");
        std::thread::sleep(watch::DEBOUNCE);
        let settled = call("page.poll", &json!({"path": path})).unwrap();
        assert_eq!(settled["spec"], call("page.stamp", &json!({"path": path})).unwrap());
        assert_eq!(call("page.poll", &json!({"path": path})).unwrap(), quiet);
        call("page.close", &json!({"path": path})).unwrap();
        assert!(!boards().contains_key(&path));
    }

    #[test]
    fn the_editor_is_told_what_is_wrong_and_where() {
        // Text that is not JSON is one problem.
        let broken = call("page.diagnose", &json!({"text": "{\"format\": }"})).unwrap();
        assert_eq!(broken.as_array().unwrap().len(), 1, "{broken}");
        let text = "{\"format\": \"khonsu-page\", \"version\": 1,\n\"root\": {\"type\": \"row\", \"title\": \"é😀\", \"children\": [{\"type\": \"nope\"},\n{\"type\": \"card\", \"query\": \"gone\"}]}}";
        let problems = call("page.diagnose", &json!({"text": text})).unwrap();
        let problems = problems.as_array().unwrap();
        assert_eq!(problems.len(), 2, "{problems:?}");
        let line = text.lines().nth(1).unwrap();
        let at = line[..line.find("\"nope\"").unwrap()].encode_utf16().count();
        assert_eq!((problems[0]["line"].as_u64(), problems[0]["column"].as_u64()), (Some(1), Some(at as u64)));
        assert_eq!(problems[0]["endColumn"], at + 6);
        assert_eq!(problems[1]["line"], 2);
        // Columns count UTF-16 code units, lines from 0.
        assert_eq!(position("é😀x\ny", 7), (0, 4));
        assert_eq!(position("é😀x\ny", 9), (1, 1));
    }
}
