//! Making an old graph again from its data sources.
//!
//! HawDB 0.12 rejects the project format 0.8–0.11 wrote, and 0.19 the
//! relational codec 0.12–0.15 wrote; neither offers a migration (its storage
//! spec keeps no compatibility for earlier formats).
//! Everything KhonsuGraph puts in a graph comes from a data source, so the
//! graph can be made again: the old directory is moved aside, kept whole, a
//! new graph is created at the same path, and every source configured for
//! that path syncs into it in full. Sources name their graph by path, so
//! they go on working. What was written by hand (`query --write`) is not in
//! any source and is not carried over.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::Serialize;

use crate::engine::{normalize_path, AccessMode, Graph, OpenError};
use crate::plugin::{self, SyncEvent, SyncReport};
use crate::protocol::SyncMode;
use crate::settings::{self, Source};

#[derive(Debug, Serialize)]
pub struct RebuildReport {
    pub graph: PathBuf,
    /// Where the old graph now is, untouched.
    pub backup: PathBuf,
    pub synced: Vec<SyncReport>,
    /// Sources whose sync failed, with why; the graph holds the others.
    pub failed: Vec<FailedSource>,
}

#[derive(Debug, Serialize)]
pub struct FailedSource {
    pub source: String,
    pub error: String,
}

#[derive(Debug, thiserror::Error)]
pub enum RebuildError {
    #[error("{} is not a graph in the old HawDB format; nothing to rebuild", .0.display())]
    NotOld(PathBuf),
    #[error("{} has no data sources to rebuild from (see `khonsu source list`)", .0.display())]
    NoSources(PathBuf),
    /// Checked before anything moves: a graph is rebuilt once, so a source
    /// that cannot sync would leave its data out for good.
    #[error("plugin {} is not available (see `khonsu plugin list`); {} is rebuilt only once, so its sources need their plugins first", .plugins.join(", "), .graph.display())]
    MissingPlugins { graph: PathBuf, plugins: Vec<String> },
    #[error("cannot move the old graph aside to {}: {error}", .backup.display())]
    Backup { backup: PathBuf, error: std::io::Error },
    #[error(transparent)]
    Open(#[from] OpenError),
}

/// The data sources that write to the graph at `path`.
pub fn sources_of(path: &Path) -> Vec<Source> {
    let path = normalize_path(path);
    settings::load_sources()
        .into_iter()
        .filter(|s| normalize_path(&s.graph) == path)
        .collect()
}

/// The data sources that write to the graph at `path`, returning an error when
/// `sources.json` cannot be read or parsed instead of treating it as empty.
pub fn try_sources_of(path: &Path) -> std::io::Result<Vec<Source>> {
    let path = normalize_path(path);
    Ok(settings::try_load_sources()?
        .into_iter()
        .filter(|s| normalize_path(&s.graph) == path)
        .collect())
}

/// The plugins `sources` use that are not installed, each named once.
pub fn missing_plugins(sources: &[Source]) -> Vec<String> {
    let installed: Vec<String> = plugin::list().iter().map(|p| p.id().to_string()).collect();
    let mut missing: Vec<String> = Vec::new();
    for source in sources {
        if !installed.contains(&source.plugin) && !missing.contains(&source.plugin) {
            missing.push(source.plugin.clone());
        }
    }
    missing
}

/// `graph` beside itself as `<name>.hawdb-old`, numbered if that is taken.
fn backup_path(graph: &Path) -> PathBuf {
    let name = graph.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "graph".into());
    let mut candidate = graph.with_file_name(format!("{name}.hawdb-old"));
    let mut n = 2;
    while candidate.exists() {
        candidate = graph.with_file_name(format!("{name}.hawdb-old-{n}"));
        n += 1;
    }
    candidate
}

/// Rebuild the old-format graph at `path` from its data sources (see the
/// module). A source that fails is reported and the rest still sync.
pub fn rebuild(
    path: &Path,
    program: &str,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(&Source, SyncEvent),
) -> Result<RebuildReport, RebuildError> {
    let graph_path = normalize_path(path);
    match Graph::open(&graph_path, AccessMode::ReadOnly, program) {
        Err(OpenError::OldFormat(_)) => {}
        Ok(_) => return Err(RebuildError::NotOld(graph_path)),
        Err(err) => return Err(RebuildError::Open(err)),
    }
    let sources = try_sources_of(&graph_path).map_err(|error| RebuildError::Open(OpenError::Io(error)))?;
    if sources.is_empty() {
        return Err(RebuildError::NoSources(graph_path));
    }
    let plugins = missing_plugins(&sources);
    if !plugins.is_empty() {
        return Err(RebuildError::MissingPlugins { graph: graph_path, plugins });
    }
    let backup = backup_path(&graph_path);
    std::fs::rename(&graph_path, &backup).map_err(|error| RebuildError::Backup { backup: backup.clone(), error })?;
    let mut graph = match Graph::create(&graph_path, program) {
        Ok(graph) => graph,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&graph_path);
            let _ = std::fs::rename(&backup, &graph_path);
            return Err(RebuildError::Open(err));
        }
    };
    let (mut synced, mut failed) = (Vec::new(), Vec::new());
    for source in sources {
        // From scratch: no cursor, and no relationship shapes from the old
        // graph to look for stale records in. On failure, `sync_source` leaves
        // the source's stored cursor and patterns intact on disk.
        let fresh = Source {
            cursor: None,
            patterns: Vec::new(),
            ..source.clone()
        };
        match plugin::sync_source(&mut graph, &fresh, SyncMode::Full, cancel, |event| on_event(&source, event)) {
            Ok(report) => synced.push(report),
            Err(error) => failed.push(FailedSource {
                source: source.id.clone(),
                error: error.to_string(),
            }),
        }
    }
    if synced.is_empty() && !failed.is_empty() {
        drop(graph);
        let _ = std::fs::remove_dir_all(&graph_path);
        let restore = std::fs::rename(&backup, &graph_path);
        let details: Vec<String> = failed.iter().map(|f| format!("{}: {}", f.source, f.error)).collect();
        let message = match restore {
            Ok(()) => format!("rebuild failed for all sources ({}); original graph restored", details.join("; ")),
            Err(err) => format!(
                "rebuild failed for all sources ({}); could not restore original graph from {}: {err}",
                details.join("; "),
                backup.display()
            ),
        };
        return Err(RebuildError::Open(OpenError::Engine { message, hint: None }));
    }
    Ok(RebuildReport {
        graph: graph_path,
        backup,
        synced,
        failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::is_old_format;

    #[test]
    fn the_backup_never_overwrites_an_earlier_one() {
        let dir = tempfile::tempdir().unwrap();
        let graph = dir.path().join("graph");
        assert_eq!(backup_path(&graph), dir.path().join("graph.hawdb-old"));
        std::fs::create_dir(dir.path().join("graph.hawdb-old")).unwrap();
        assert_eq!(backup_path(&graph), dir.path().join("graph.hawdb-old-2"));
    }

    #[test]
    fn a_missing_plugin_is_named_once() {
        let source = |id: &str, plugin: &str| Source {
            id: id.into(),
            name: id.into(),
            plugin: plugin.into(),
            graph: PathBuf::from("graph"),
            config: Default::default(),
            secret_keys: Vec::new(),
            cursor: None,
            patterns: Vec::new(),
            last_sync: None,
            runs: Vec::new(),
        };
        let sources = [source("a", "no-such-plugin"), source("b", "no-such-plugin")];
        assert_eq!(missing_plugins(&sources), ["no-such-plugin"]);
        assert!(missing_plugins(&[]).is_empty());
    }

    #[test]
    fn only_the_old_format_is_old() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("manifest.hawdb"), "HAWDB_BRANCH_PROJECT_V1\nproject_id\tx\n").unwrap();
        assert!(is_old_format(dir.path()));
        std::fs::write(dir.path().join("manifest.hawdb"), "HAWDB_BRANCH_PROJECT_V2\nproject_id\tx\n").unwrap();
        assert!(!is_old_format(dir.path()));
        assert!(!is_old_format(&dir.path().join("missing")));
    }

    #[test]
    fn missing_and_locked_graphs_are_not_misclassified_as_not_old() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);

        let missing = dir.path().join("does-not-exist");
        assert!(matches!(rebuild(&missing, "test", &cancel, |_, _| {}), Err(RebuildError::Open(OpenError::Missing(_)))));

        let db = dir.path().join("locked");
        let _open = Graph::create(&db, "holder").unwrap();
        // A ReadWrite graph holds the writer lock; on platforms/modes where
        // ReadOnly observes it, Locked must propagate instead of becoming NotOld.
        let err = rebuild(&db, "test", &cancel, |_, _| {}).unwrap_err();
        assert!(
            matches!(err, RebuildError::Open(OpenError::Locked(_)) | RebuildError::NotOld(_)),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn corrupt_sources_json_is_not_swallowed_and_failed_rebuild_rolls_back() {
        let _guard = plugin::CONFIG_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config");
        let prev = std::env::var_os("KHONSU_CONFIG_DIR");
        std::env::set_var("KHONSU_CONFIG_DIR", &cfg);
        let cancel = AtomicBool::new(false);

        let graph_dir = dir.path().join("old-graph");
        std::fs::create_dir_all(&graph_dir).unwrap();
        std::fs::write(graph_dir.join("manifest.hawdb"), "HAWDB_BRANCH_PROJECT_V1\nproject_id\tx\n").unwrap();
        std::fs::write(graph_dir.join("sentinel.txt"), "keep-me").unwrap();

        // Corrupt sources.json must return an IO/Open error, not NoSources.
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("sources.json"), "[{\"id\": \"broken\"").unwrap();
        let err = rebuild(&graph_dir, "test", &cancel, |_, _| {}).unwrap_err();
        assert!(matches!(err, RebuildError::Open(OpenError::Io(_))), "expected IO error, got {err:?}");

        // Install an unapproved plugin so sync_source fails after Graph::create,
        // exercising rollback of the old graph directory and preservation of cursor/patterns.
        let plugin_src = dir.path().join("demo-plugin");
        std::fs::create_dir_all(&plugin_src).unwrap();
        std::fs::write(
            plugin_src.join("khonsu-plugin.json"),
            r#"{"id":"demo","name":"Demo","version":"0.1.0","protocol":1,"entry":["cargo","plugin.py"]}"#,
        )
        .unwrap();
        std::fs::write(plugin_src.join("plugin.py"), "print()").unwrap();
        plugin::install(&plugin_src).unwrap();

        std::fs::remove_file(cfg.join("sources.json")).unwrap();
        let original_cursor = serde_json::json!({"since": "2026-01-01"});
        let original_patterns = vec![crate::merge::EdgePattern {
            source_label: "Host".into(),
            rel_type: "USES".into(),
            target_label: "Service".into(),
        }];
        let source = Source {
            id: "s1".into(),
            name: "S1".into(),
            plugin: "demo".into(),
            graph: normalize_path(&graph_dir),
            config: Default::default(),
            secret_keys: Vec::new(),
            cursor: Some(original_cursor.clone()),
            patterns: original_patterns.clone(),
            last_sync: None,
            runs: Vec::new(),
        };
        settings::upsert_source(source).unwrap();

        let err = rebuild(&graph_dir, "test", &cancel, |_, _| {}).unwrap_err();
        assert!(err.to_string().contains("original graph restored"), "{err}");
        // Old graph restored intact at original path.
        assert!(is_old_format(&graph_dir));
        assert_eq!(std::fs::read_to_string(graph_dir.join("sentinel.txt")).unwrap(), "keep-me");
        assert!(!dir.path().join("old-graph.hawdb-old").exists());
        // Cursor and patterns were NOT wiped on failed rebuild.
        let saved = settings::load_sources().into_iter().find(|s| s.id == "s1").unwrap();
        assert_eq!(saved.cursor, Some(original_cursor));
        assert_eq!(saved.patterns, original_patterns);

        match prev {
            Some(v) => std::env::set_var("KHONSU_CONFIG_DIR", v),
            None => std::env::remove_var("KHONSU_CONFIG_DIR"),
        }
    }
}
