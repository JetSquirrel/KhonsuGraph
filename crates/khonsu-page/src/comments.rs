//! Review comments on a page: threads pinned to its blocks, for the
//! person looking at the page and the agent that wrote it to talk over.
//!
//! The threads live beside the spec, in `NAME.page.comments.json`, rather than
//! in the window or the history store: an agent reads and answers them with
//! `khonsu page comments` (or just reads the file) without a window running,
//! and they travel with the spec the way its `source` files do. The window
//! writes a comment the moment it is posted and watches the file, so a reply
//! the agent writes shows up on the block it is about.
//!
//! Both sides write the whole file, so every change is a read-modify-write
//! from disk, never from a copy held since. It goes through
//! `khonsu_core::store`: the file is locked across the read and the write, so
//! a person's comment and an agent's reply made in the same moment both land,
//! and it is replaced whole, so neither ever reads half of it. The lock is a
//! `NAME.page.comments.json.lock` beside it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::model;

/// Who wrote a comment: the person in the window, or an agent over the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    User,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub author: Author,
    /// Which agent wrote it — Claude, Codex, DeepSeek… — as `presence` names
    /// it, for its avatar. Absent on the person's comments and on agents'
    /// comments written before agents were named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub text: String,
    /// When it was written, RFC 3339 in local time.
    pub at: String,
}

/// One conversation about one block. Resolved threads stay in the file, out of
/// the way, so what was asked and what was done remains on record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    /// The block's name, as in `block "name"`.
    pub block: String,
    #[serde(default)]
    pub resolved: bool,
    pub comments: Vec<Comment>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Comments {
    #[serde(default)]
    pub threads: Vec<Thread>,
}

impl Comments {
    /// The threads on one block, open ones first, each group oldest first.
    pub fn on_block<'a>(&'a self, block: &str) -> Vec<&'a Thread> {
        let mut threads: Vec<&Thread> = self.threads.iter().filter(|t| t.block == block).collect();
        threads.sort_by_key(|t| t.resolved);
        threads
    }

    /// How many unresolved threads a block has.
    pub fn open_on(&self, block: &str) -> usize {
        self.threads
            .iter()
            .filter(|t| t.block == block && !t.resolved)
            .count()
    }

    /// Start a thread on `block`; returns its id.
    pub fn add(&mut self, block: &str, author: Author, text: &str) -> String {
        let next = self
            .threads
            .iter()
            .filter_map(|t| t.id.strip_prefix('c')?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("c{next}");
        self.threads.push(Thread {
            id: id.clone(),
            block: block.to_string(),
            resolved: false,
            comments: vec![comment(author, text)],
        });
        id
    }

    /// Answer a thread. A reply to a resolved thread reopens it: it is being
    /// talked about again.
    pub fn reply(&mut self, id: &str, author: Author, text: &str) -> Result<(), String> {
        let thread = self.thread_mut(id)?;
        thread.comments.push(comment(author, text));
        thread.resolved = false;
        Ok(())
    }

    pub fn set_resolved(&mut self, id: &str, resolved: bool) -> Result<(), String> {
        self.thread_mut(id)?.resolved = resolved;
        Ok(())
    }

    fn thread_mut(&mut self, id: &str) -> Result<&mut Thread, String> {
        self.threads
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("No comment thread {id:?}"))
    }
}

fn comment(author: Author, text: &str) -> Comment {
    Comment {
        author,
        // An agent's comment is written by its own command, whose
        // environment says which agent it is.
        name: (author == Author::Agent).then(crate::presence::agent_name),
        text: text.trim().to_string(),
        at: khonsu_core::util::format_rfc3339(khonsu_core::util::unix_now()),
    }
}

/// Where a spec's comments live: `orders.page` → `orders.page.comments.json`.
pub fn path_for(spec: &Path) -> PathBuf {
    let mut name = spec.file_name().map(OsString::from).unwrap_or_default();
    name.push(".comments.json");
    spec.with_file_name(name)
}

/// The comments on a spec. No file yet is no comments, not an error.
pub fn load(spec: &Path) -> Result<Comments, String> {
    khonsu_core::store::read(&path_for(spec)).map(Option::unwrap_or_default).map_err(|e| e.to_string())
}

/// Why a change to the comments failed: the file, or what was asked.
enum Failure {
    Io(std::io::Error),
    Change(String),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Io(error)
    }
}

/// Load, change, save, as one step with the file locked: every write starts
/// from what is on disk now, and none is lost to another made meanwhile. A
/// file that can't be read is left as it is, and so is one whose change fails.
pub fn update<T>(
    spec: &Path,
    change: impl FnOnce(&mut Comments) -> Result<T, String>,
) -> Result<(T, Comments), String> {
    khonsu_core::store::update(&path_for(spec), |comments: &mut Comments| change(comments).map_err(Failure::Change)).map_err(|failure| match failure {
        Failure::Io(error) => error.to_string(),
        Failure::Change(message) => message,
    })
}

/// A thread as an agent reads it: with the block it is on — its title, query
/// and the lines it is written on — so the change asked for can be made.
pub fn describe(source: &str, thread: &Thread) -> Json {
    let page = model::read_partial(source).0;
    let site = page.blocks.iter().find(|p| p.name == thread.block);
    json!({
        "id": thread.id,
        "block": thread.block,
        "block_title": site.and_then(|s| s.title.clone()),
        "block_query": site.map(|s| &s.query).filter(|query| !query.is_empty()),
        "block_lines": site.map(|s| [s.at.line, s.end_line]),
        "block_missing": site.is_none(),
        "resolved": thread.resolved,
        "comments": thread.comments,
    })
}

/// The ids of a page's blocks, as far as it reads: text that is not JSON has
/// none, and its threads are still listed by name.
pub fn block_names(source: &str) -> Vec<String> {
    model::read_partial(source).0.blocks.into_iter().map(|block| block.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_comments_file_sits_beside_the_spec() {
        assert_eq!(
            path_for(Path::new("dir/orders.page")),
            PathBuf::from("dir/orders.page.comments.json")
        );
    }

    #[test]
    fn threads_number_on_and_a_reply_reopens() {
        let mut comments = Comments::default();
        let a = comments.add("revenue", Author::User, "  Sort the bars  ");
        let b = comments.add("orders", Author::User, "Weekly, not daily?");
        assert_eq!((a.as_str(), b.as_str()), ("c1", "c2"));
        assert_eq!(comments.threads[0].comments[0].text, "Sort the bars");

        comments.set_resolved(&a, true).unwrap();
        assert_eq!(comments.open_on("revenue"), 0);
        comments
            .reply(&a, Author::Agent, "Sorted descending")
            .unwrap();
        assert_eq!(comments.open_on("revenue"), 1);
        assert!(comments.reply("c9", Author::Agent, "?").is_err());

        // Resolved threads sort after open ones.
        comments.add("revenue", Author::User, "Another");
        comments.set_resolved("c1", true).unwrap();
        let ids: Vec<_> = comments
            .on_block("revenue")
            .iter()
            .map(|t| t.id.clone())
            .collect();
        assert_eq!(ids, ["c3", "c1"]);
    }

    /// #69: a person and an agent commenting at once could each read the file
    /// before the other wrote, and the later write dropped the earlier thread.
    #[test]
    fn comments_made_at_the_same_moment_all_land() {
        let dir = tempfile::tempdir().unwrap();
        let spec = dir.path().join("d.page");
        std::thread::scope(|scope| {
            for writer in 0..6 {
                let spec = &spec;
                scope.spawn(move || {
                    let author = if writer % 2 == 0 { Author::User } else { Author::Agent };
                    for step in 0..10 {
                        update(spec, |c| Ok(c.add("p", author, &format!("{writer}-{step}")))).unwrap();
                        // Never half a file, whoever is writing.
                        load(spec).unwrap();
                    }
                });
            }
        });
        let all = load(&spec).unwrap();
        assert_eq!(all.threads.len(), 60);
        let mut ids: Vec<&str> = all.threads.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 60, "no two threads share an id");
    }

    #[test]
    fn a_comments_file_that_cannot_be_read_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let spec = dir.path().join("d.page");
        let broken = "{\"threads\": [{\"id\": \"c1\"";
        std::fs::write(path_for(&spec), broken).unwrap();
        assert!(load(&spec).is_err());
        let error = update(&spec, |c| Ok(c.add("p", Author::Agent, "hi"))).unwrap_err();
        assert!(error.contains("d.page.comments.json"), "{error}");
        assert_eq!(std::fs::read_to_string(path_for(&spec)).unwrap(), broken);
        // A change that is refused writes nothing.
        std::fs::remove_file(path_for(&spec)).unwrap();
        assert!(update(&spec, |c| c.reply("c9", Author::Agent, "?")).is_err());
        assert!(!path_for(&spec).exists());
    }

    #[test]
    fn the_file_round_trips() {
        let dir = std::env::temp_dir().join(format!("khonsu_comments_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = dir.join("d.page");
        assert_eq!(load(&spec).unwrap(), Comments::default());
        let (id, _) = update(&spec, |c| Ok(c.add("p", Author::User, "hi"))).unwrap();
        let loaded = load(&spec).unwrap();
        assert_eq!(loaded.threads[0].id, id);
        assert_eq!(loaded.threads[0].comments[0].author, Author::User);
        std::fs::remove_dir_all(&dir).ok();
    }
}
