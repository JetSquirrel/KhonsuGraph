//! Agent detection (`KHONSU_AGENT` and tool environment variables) for audit
//! logs, comment authors, and approval guards, plus the wire types kept for the
//! legacy `khonsu dash presence` command.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// What an agent reports doing to a plot or dashboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Reading,
    Editing,
    Checking,
    Replying,
    Idle,
}

impl Activity {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "reading" => Some(Self::Reading),
            "editing" => Some(Self::Editing),
            "idle" | "done" => Some(Self::Idle),
            _ => None,
        }
    }
}

/// One line from `khonsu dash presence` to the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub path: String,
    pub agent: String,
    pub activity: Activity,
    #[serde(default)]
    pub plots: Vec<String>,
}

/// The environment variables that give an agent away, and its name.
pub const AGENT_VARIABLES: &[(&str, &str)] = &[
    ("CLAUDECODE", "Claude"),
    ("CLAUDE_CODE_ENTRYPOINT", "Claude"),
    ("CODEX_SANDBOX", "Codex"),
    ("CODEX_HOME", "Codex"),
    ("CURSOR_AGENT", "Cursor"),
    ("CURSOR_TRACE_ID", "Cursor"),
    ("GEMINI_CLI", "Gemini"),
];

/// The agent running this command, when one says so (`KHONSU_AGENT`) or its
/// environment gives it away. `None` is not proof that a person is typing:
/// an agent can leave these unset.
pub fn detected_agent() -> Option<String> {
    if let Some(name) = std::env::var("KHONSU_AGENT").ok().filter(|name| !name.trim().is_empty()) {
        return Some(name.trim().to_string());
    }
    AGENT_VARIABLES
        .iter()
        .find(|(variable, _)| std::env::var_os(variable).is_some())
        .map(|(_, name)| (*name).to_string())
}

/// The name the window shows for whoever runs this command: `KHONSU_AGENT`
/// when set, else the agent the environment gives away, else "Agent".
pub fn agent_name() -> String {
    detected_agent().unwrap_or_else(|| "Agent".into())
}

fn absolute(spec: &Path) -> String {
    std::path::absolute(spec)
        .unwrap_or_else(|_| spec.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Send a legacy presence update to the running window, if there is one.
/// Returns whether a window received it.
pub fn announce_as(spec: &Path, activity: Activity, plots: Vec<String>, agent: String) -> bool {
    crate::remote::notify(&crate::remote::Message::Presence(Update {
        path: absolute(spec),
        agent,
        activity,
        plots,
    }))
}
