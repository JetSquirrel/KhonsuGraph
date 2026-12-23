//! `shell.*` methods (see `lib.rs`): what the window around the workspace asks of Rust.
//!
//! | file | what |
//! |---|---|
//! | `crash.rs` | the log file, crash reports, the "last run crashed" notice |
//! | `setup.rs` | the `khonsu` command on the PATH, the agent skill, the brief for other agents |
//! | `update.rs` | updates from GitHub Releases: check, download, verify, replace on quit |
//! | `remote.rs` | `khonsu` commands reaching the window |
//!
//! Here: starting and quitting, the checks behind the Open graph / New graph dialog, and saved
//! investigations.

use std::path::{Path, PathBuf};
use std::sync::Once;

use khonsu_core::investigation::Investigation;
use khonsu_core::location::{self, FolderCheck, NewGraphProblem};
use khonsu_core::settings::Settings;
use serde_json::{json, Value as Json};

use crate::{arg, db, error_json, error_of, json as to_json, unknown, Reply};

pub mod crash;
pub mod remote;
pub mod setup;
pub mod update;

pub use crash::log;

/// A pasted path often comes with quotes around it.
fn clean_path(text: &str) -> PathBuf {
    PathBuf::from(text.trim().trim_matches('"'))
}

fn display_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// What a choice is, for the window to say: `kind`, and what its message names.
fn check_json(check: &FolderCheck) -> Json {
    match check {
        FolderCheck::Graph => json!({"kind": "graph"}),
        FolderCheck::Missing => json!({"kind": "missing"}),
        FolderCheck::File { csv: true } => json!({"kind": "csv"}),
        FolderCheck::File { csv: false } => json!({"kind": "file"}),
        FolderCheck::InsideGraph(graph) => json!({"kind": "inside", "graph": graph}),
        FolderCheck::HoldsGraphs(graphs) => json!({"kind": "holds", "graphs": graphs.iter().map(|graph| display_name(graph)).collect::<Vec<_>>()}),
        FolderCheck::NotAGraph => json!({"kind": "not_a_graph"}),
    }
}

fn problem_json(problem: &NewGraphProblem) -> Json {
    match problem {
        NewGraphProblem::NoName => json!({"problem": "no_name"}),
        NewGraphProblem::BadName => json!({"problem": "bad_name"}),
        NewGraphProblem::NoLocation => json!({"problem": "no_location"}),
        NewGraphProblem::LocationMissing => json!({"problem": "location_missing"}),
        NewGraphProblem::Taken(path) => json!({"problem": "taken", "path": path}),
    }
}

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // Starts what runs for the window's life, once: the log file and the crash hook, the clean-up
        // after the last update, the line `khonsu` commands reach the window by.
        // → {version, hawdb, crash: {path, summary} | null, updateAtLaunch, uiSize: string | null}.
        // `crash` is a report the last run left, told once. Quick: called inside the window's start.
        "shell.start" => {
            static STARTED: Once = Once::new();
            STARTED.call_once(|| {
                crash::init();
                update::clean_up();
                remote::serve();
            });
            let crashed = crash::take_pending();
            Ok(json!({
                "version": update::CURRENT,
                "hawdb": khonsu_core::HAWDB_VERSION,
                "crash": crashed.map(|report| json!({"path": report.path, "summary": report.summary})),
                "updateAtLaunch": Settings::get_value("update_check").is_some_and(|value| value == "on"),
                "uiSize": Settings::get_value("ui_size"),
            }))
        }
        // The window is quitting: puts a downloaded release in place, and stops listening for commands.
        "shell.quit" => {
            update::install();
            remote::stop();
            Ok(Json::Null)
        }
        // → the logs folder's path, made if it was not there.
        "shell.logsDir" => {
            let dir = crash::logs_dir().ok_or("no logs folder")?;
            std::fs::create_dir_all(&dir).ok();
            to_json(&dir)
        }
        // {id, reply}: the window's answer to a `shell.remote` event. → whether the command still waited.
        "shell.answer" => Ok(json!(remote::answer(arg(args, "id")?, arg(args, "reply")?))),

        // {text}: what was typed or pasted as a graph to open.
        // → {path, name, kind: "graph" | "missing" | "csv" | "file" | "inside" | "holds" | "not_a_graph",
        //    graph?: the graph it is inside, graphs?: the names of the graphs it holds}.
        "shell.checkFolder" => {
            let path = clean_path(&arg::<String>(args, "text")?);
            let mut check = check_json(&location::check_graph_folder(&path));
            check["name"] = json!(display_name(&path));
            check["path"] = json!(path);
            Ok(check)
        }
        // {location, name}: where a new graph would go. → {path} | {problem: "no_name" | "bad_name" |
        // "no_location" | "location_missing" | "taken", path?: the folder that is taken}.
        "shell.newGraphPath" => {
            let place = clean_path(&arg::<String>(args, "location")?);
            Ok(match location::new_graph_path(&place, &arg::<String>(args, "name")?) {
                Ok(path) => json!({ "path": path }),
                Err(problem) => problem_json(&problem),
            })
        }
        // {recent: [path]} → the first place a graph can really be made, or null. Slow: it makes and
        // removes a real graph.
        "shell.suggestLocation" => {
            let recent: Vec<PathBuf> = arg::<Option<Vec<PathBuf>>>(args, "recent")?.unwrap_or_default();
            let home = dirs::home_dir();
            to_json(&location::suggest_location(&recent, home.as_deref(), db::PROGRAM))
        }

        // {path} → {saved: Investigation, graph: its graph's path, isOpen: that graph is the open one,
        // exists: the graph's folder is there}. Fails (`kind` as `FileError`'s) on a file it cannot use.
        "shell.loadInvestigation" => {
            let saved = Investigation::load(&arg::<PathBuf>(args, "path")?).map_err(|error| error_of(error.kind, error.message))?;
            let graph = khonsu_core::normalize_path(&saved.graph);
            let open = db::current().map(|open| khonsu_core::normalize_path(&open.path));
            Ok(json!({"saved": saved, "graph": graph, "isOpen": open.as_ref() == Some(&graph), "exists": graph.is_dir()}))
        }
        // {saved: Investigation} → Reopened: the saved investigation run again on the open graph.
        "shell.reopenInvestigation" => {
            let saved: Investigation = arg(args, "saved")?;
            to_json(&db::reopen_investigation(&saved).map_err(error_json)?)
        }

        // Where the command and the skill stand. Slow on Windows, where it asks PowerShell.
        // → {command: {state: "installed" | "elsewhere" | "not_installed", path?},
        //    skill: {state: "current" | "outdated" | "not_installed", path?}}.
        "shell.setupStatus" => {
            let command = match setup::command_status() {
                setup::CommandStatus::Installed(path) => json!({"state": "installed", "path": path}),
                setup::CommandStatus::Elsewhere(path) => json!({"state": "elsewhere", "path": path}),
                setup::CommandStatus::NotInstalled => json!({"state": "not_installed"}),
            };
            let skill = match setup::claude_skill_status() {
                setup::SkillStatus::Current(path) => json!({"state": "current", "path": path}),
                setup::SkillStatus::Outdated(path) => json!({"state": "outdated", "path": path}),
                setup::SkillStatus::NotInstalled => json!({"state": "not_installed"}),
            };
            Ok(json!({"command": command, "skill": skill}))
        }
        // Puts `khonsu` on the PATH. → {path, needsPath}. Fails with `kind` "no_program",
        // "move_to_applications", "not_ours" (with `path`), "cancelled", or "error" and the reason.
        "shell.installCommand" => match setup::install_command() {
            Ok(installed) => Ok(json!({"path": installed.path, "needsPath": installed.needs_path})),
            Err(error) => Err(json!({"kind": error.kind(), "message": error.to_string(), "path": error.path()}).to_string()),
        },
        // Writes the agent skill. → the folder it is in.
        "shell.installSkill" => to_json(&setup::install_claude_skill().map_err(|e| format!("{e:#}"))?),
        // {installed: the command is on the PATH} → the brief to paste into another agent.
        "shell.agentPrompt" => Ok(json!(setup::agent_prompt_for(arg::<Option<bool>>(args, "installed")?.unwrap_or(false)))),

        // → the update's status: {state: "idle" | "checking" | "upToDate" | "available" | "downloading" |
        // "ready" | "failed", tag?, url?, error?}. Each change also comes as a `shell.update` event.
        "shell.updateStatus" => to_json(&update::status()),
        // Checks for a newer release and downloads it; nothing while a check runs or a release waits.
        "shell.updateCheck" => {
            update::check();
            Ok(Json::Null)
        }
        // Asks for the downloaded release to be opened once the window has quit. → whether one waits:
        // the window quits when it does.
        "shell.updateRelaunch" => Ok(json!(update::relaunch_on_quit())),
        _ => unknown(method),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_path_loses_its_quotes_and_spaces() {
        assert_eq!(clean_path("  \"E:\\graphs\\shop\" "), PathBuf::from("E:\\graphs\\shop"));
    }

    #[test]
    fn only_a_graph_goes_without_a_warning() {
        assert_eq!(check_json(&FolderCheck::Graph)["kind"], "graph");
        for check in [
            FolderCheck::Missing,
            FolderCheck::File { csv: true },
            FolderCheck::File { csv: false },
            FolderCheck::InsideGraph(PathBuf::from("g")),
            FolderCheck::HoldsGraphs(vec![PathBuf::from("g")]),
            FolderCheck::NotAGraph,
        ] {
            assert_ne!(check_json(&check)["kind"], "graph", "{check:?}");
        }
    }

    #[test]
    fn a_new_graph_names_its_folder_or_what_is_wrong() {
        let dir = std::env::temp_dir().join(format!("khonsu_shell_new_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let place = dir.display().to_string();
        let made = call("shell.newGraphPath", &json!({"location": format!("\"{place}\""), "name": "shop"})).unwrap();
        assert_eq!(made["path"], json!(dir.join("shop")));
        assert_eq!(call("shell.newGraphPath", &json!({"location": place, "name": ""})).unwrap()["problem"], "no_name");
        assert_eq!(call("shell.newGraphPath", &json!({"location": "", "name": "shop"})).unwrap()["problem"], "no_location");
        let checked = call("shell.checkFolder", &json!({"text": place})).unwrap();
        assert_eq!(checked["kind"], "not_a_graph");
        assert_eq!(checked["name"], json!(display_name(&dir)));
        std::fs::remove_dir_all(&dir).ok();
    }
}
