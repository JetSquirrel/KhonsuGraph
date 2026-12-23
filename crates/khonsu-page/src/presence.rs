//! Agent detection (`KHONSU_AGENT` and tool environment variables) for audit
//! logs, comment authors, and approval guards.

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
