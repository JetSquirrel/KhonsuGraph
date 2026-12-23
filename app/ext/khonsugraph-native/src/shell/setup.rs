//! Putting the `khonsu` command on the PATH, and telling AI agents about it,
//! after DuckLocal's "Command line & AI" dialog.
//!
//! `khonsu` is a program of its own that ships beside the window's (see
//! [`khonsu_program`]). On macOS and Linux the command is a link named
//! `khonsu` to it; on Windows, where a command is found by file name, the
//! folder holding `khonsu.exe` goes on the user's Path. Installing the app
//! does neither, and an agent that has never heard of KhonsuGraph will not go
//! looking. Both are one click from the window.
//!
//! Blocking functions; the window reaches them through `Khonsu.call`, off the
//! UI thread. On macOS the install may wait on the system's administrator
//! prompt.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context as _, Result};

/// The skill agents load to learn the CLI: `skills/khonsugraph` in this
/// repository, compiled in so the app can install the copy that matches it.
const SKILL: &str = include_str!("../../../../../skills/khonsugraph/SKILL.md");
const SKILL_CLI_REFERENCE: &str = include_str!("../../../../../skills/khonsugraph/references/cli.md");

/// Where the command stands on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandStatus {
    /// `khonsu` resolves to the copy beside this app.
    Installed(PathBuf),
    /// The install location holds something else: another copy of
    /// KhonsuGraph (an older download, a source build), or a file that is not
    /// ours. macOS and Linux only; Windows adds a folder to Path instead.
    #[cfg_attr(windows, allow(dead_code))]
    Elsewhere(PathBuf),
    NotInstalled,
}

/// What `install_command` did, for the confirmation the window shows.
#[derive(Clone, Debug)]
pub struct Installed {
    pub path: PathBuf,
    /// Linux only: `~/.local/bin` is not on the PATH, so a new shell will not
    /// find the command until it is added.
    pub needs_path: bool,
}

/// Why the command or the skill was not installed. The window has words of
/// its own for the first four; the rest come as they are.
#[derive(Debug)]
pub enum SetupError {
    /// This copy of KhonsuGraph has no `khonsu` beside it (a development run).
    NoProgram,
    /// The app runs from a disk image or a translocated copy.
    MoveToApplications,
    /// The install location holds a real file that is not ours.
    NotOurs(PathBuf),
    /// The administrator prompt was cancelled.
    Cancelled,
    Other(anyhow::Error),
}

impl SetupError {
    /// What the window calls it.
    pub fn kind(&self) -> &'static str {
        match self {
            SetupError::NoProgram => "no_program",
            SetupError::MoveToApplications => "move_to_applications",
            SetupError::NotOurs(_) => "not_ours",
            SetupError::Cancelled => "cancelled",
            SetupError::Other(_) => "error",
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            SetupError::NotOurs(path) => Some(path),
            _ => None,
        }
    }
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetupError::NoProgram => f.write_str("this copy of KhonsuGraph has no khonsu program beside it"),
            SetupError::MoveToApplications => f.write_str("KhonsuGraph runs from a disk image or a temporary copy"),
            SetupError::NotOurs(path) => write!(f, "{} exists and was not made by KhonsuGraph", path.display()),
            SetupError::Cancelled => f.write_str("the installation was cancelled"),
            SetupError::Other(error) => write!(f, "{error:#}"),
        }
    }
}

impl From<anyhow::Error> for SetupError {
    fn from(error: anyhow::Error) -> Self {
        SetupError::Other(error)
    }
}

/// This executable, resolved through symlinks. Not on Windows, where
/// canonicalizing yields a `\\?\C:\…` path that has no business in `Path`.
fn executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("Cannot locate the KhonsuGraph executable")?;
    Ok(if cfg!(windows) { exe } else { exe.canonicalize().unwrap_or(exe) })
}

/// The `khonsu` program this copy of KhonsuGraph ships: the one path the
/// command is linked to. It sits beside the window's executable, or in a
/// macOS bundle in `Contents/MacOS/` or `Contents/Resources/`. `None` when
/// this copy has none, as a development run does.
pub fn khonsu_program() -> Option<PathBuf> {
    khonsu_program_from(&executable().ok()?)
}

fn khonsu_program_from(exe: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "khonsu.exe" } else { "khonsu" };
    let beside = exe.parent()?;
    let mut places = vec![beside.to_path_buf()];
    if let Some(contents) = exe.ancestors().find(|path| path.file_name().is_some_and(|name| name == "Contents") && path.parent().is_some_and(|app| app.extension().is_some_and(|ext| ext == "app"))) {
        places.push(contents.join("MacOS"));
        places.push(contents.join("Resources"));
    }
    places.into_iter().map(|place| place.join(name)).find(|program| program.is_file())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// --- macOS and Linux: a symlink in a directory on the PATH -----------------

/// `/usr/local/bin` on macOS: on the default PATH of every shell, and where
/// `code`, `subl` and the rest put theirs. `~/.local/bin` on Linux: the XDG
/// place for a user's own commands, no root needed.
#[cfg(unix)]
fn link_path() -> Result<PathBuf> {
    if cfg!(target_os = "macos") {
        Ok(PathBuf::from("/usr/local/bin/khonsu"))
    } else {
        let home = std::env::var_os("HOME").ok_or_else(|| anyhow!("HOME is not set"))?;
        Ok(PathBuf::from(home).join(".local/bin/khonsu"))
    }
}

#[cfg(unix)]
pub fn command_status() -> CommandStatus {
    let Ok(link) = link_path() else {
        return CommandStatus::NotInstalled;
    };
    if std::fs::symlink_metadata(&link).is_err() {
        return CommandStatus::NotInstalled;
    }
    // A link that is there while this copy has no `khonsu` is someone else's.
    match khonsu_program() {
        Some(cli) if same_file(&link, &cli) => CommandStatus::Installed(link),
        _ => CommandStatus::Elsewhere(link),
    }
}

#[cfg(unix)]
pub fn install_command() -> Result<Installed, SetupError> {
    let cli = khonsu_program().ok_or(SetupError::NoProgram)?;
    let text = cli.to_string_lossy();
    // Opened straight from the disk image or a quarantined download, macOS
    // runs the app from a randomized read-only copy; a link to that breaks
    // the moment the image is ejected.
    if text.contains("/AppTranslocation/") || text.starts_with("/Volumes/") {
        return Err(SetupError::MoveToApplications);
    }
    let link = link_path()?;
    // Replace a link (an older copy's, most likely), never a real file: that
    // is somebody else's `khonsu`, a package manager's perhaps.
    if let Ok(meta) = std::fs::symlink_metadata(&link) {
        if !meta.file_type().is_symlink() {
            return Err(SetupError::NotOurs(link));
        }
    }
    match link_directly(&cli, &link) {
        Ok(()) => {}
        #[cfg(target_os = "macos")]
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => link_as_administrator(&cli, &link)?,
        Err(e) => return Err(anyhow::Error::new(e).context(format!("Cannot create {}", link.display())).into()),
    }
    let dir = link.parent().map(Path::to_path_buf).unwrap_or_default();
    let needs_path = !cfg!(target_os = "macos") && !on_path(&dir);
    Ok(Installed { path: link, needs_path })
}

#[cfg(unix)]
fn link_directly(target: &Path, link: &Path) -> std::io::Result<()> {
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::remove_file(link) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    std::os::unix::fs::symlink(target, link)
}

/// `/usr/local/bin` belongs to root on a Mac without Homebrew there: ask for
/// the administrator password through the system's own prompt, the way other
/// editors install their commands. The paths travel as arguments, never
/// spliced into the script, so no quoting can break it.
#[cfg(target_os = "macos")]
fn link_as_administrator(target: &Path, link: &Path) -> Result<(), SetupError> {
    let dir = link.parent().unwrap_or(Path::new("/usr/local/bin"));
    let output = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script \"mkdir -p \" & quoted form of (item 3 of argv) & \
             \" && ln -sfn \" & quoted form of (item 1 of argv) & \" \" & \
             quoted form of (item 2 of argv) with prompt \"KhonsuGraph wants to add \
             the khonsu command to your terminal.\" with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(target)
        .arg(link)
        .arg(dir)
        .output()
        .context("Cannot run osascript")?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    // -128 is the user pressing Cancel on the password prompt.
    if stderr.contains("-128") {
        return Err(SetupError::Cancelled);
    }
    Err(anyhow!("{}", stderr.trim()).into())
}

#[cfg(unix)]
fn on_path(dir: &Path) -> bool {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|entry| same_file(&entry, dir)))
        .unwrap_or(false)
}

// --- Windows: the folder of `khonsu.exe` on the user's Path ----------------

#[cfg(windows)]
pub fn command_status() -> CommandStatus {
    let Some(cli) = khonsu_program() else {
        return CommandStatus::NotInstalled;
    };
    let dir = cli.parent().map(Path::to_path_buf).unwrap_or_default();
    match user_path() {
        Ok(path) if path.split(';').any(|entry| same_file(Path::new(entry), &dir)) => CommandStatus::Installed(cli),
        _ => CommandStatus::NotInstalled,
    }
}

/// The user-scope `Path`, read from the registry rather than this process's
/// environment, which does not see a change made after it started.
#[cfg(windows)]
fn user_path() -> Result<String> {
    powershell("[Environment]::GetEnvironmentVariable('Path', 'User')", None)
}

#[cfg(windows)]
pub fn install_command() -> Result<Installed, SetupError> {
    // The package ships `khonsu.exe`; there is nothing to copy.
    let cli = khonsu_program().ok_or(SetupError::NoProgram)?;
    let dir = cli
        .parent()
        .ok_or_else(|| anyhow!("The executable has no folder"))?
        .to_string_lossy()
        .into_owned();
    // Appended to the user's Path, not the machine's: no administrator
    // needed, and new terminals see it. The folder travels in the
    // environment, never spliced into the script, so no quoting can break it.
    powershell(
        "$dir = $env:KHONSU_DIR; \
         $p = [Environment]::GetEnvironmentVariable('Path', 'User'); \
         if (-not $p) { $p = '' }; \
         if (-not (($p -split ';') -contains $dir)) { \
           [Environment]::SetEnvironmentVariable('Path', ($p.TrimEnd(';') + ';' + $dir).TrimStart(';'), 'User') \
         }",
        Some(&dir),
    )?;
    Ok(Installed { path: cli, needs_path: false })
}

#[cfg(windows)]
fn powershell(script: &str, dir: Option<&str>) -> Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = dir {
        command.env("KHONSU_DIR", dir);
    }
    let output = command.output().context("Cannot run PowerShell")?;
    if !output.status.success() {
        anyhow::bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// --- AI agents -------------------------------------------------------------

/// `~/.claude/skills/khonsugraph`: a user-level skill, so Claude Code finds it
/// in every project, not only the one it was copied into.
fn claude_skill_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .ok_or_else(|| anyhow!("Cannot find the home folder"))?;
    Ok(PathBuf::from(home).join(".claude/skills/khonsugraph"))
}

/// Whether the skill is installed, and whether it is this version's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillStatus {
    Current(PathBuf),
    Outdated(PathBuf),
    NotInstalled,
}

pub fn claude_skill_status() -> SkillStatus {
    let Ok(dir) = claude_skill_dir() else {
        return SkillStatus::NotInstalled;
    };
    claude_skill_status_in(&dir)
}

fn claude_skill_status_in(dir: &Path) -> SkillStatus {
    match std::fs::read_to_string(dir.join("SKILL.md")) {
        Ok(text) if text == SKILL => match std::fs::read_to_string(dir.join("references/cli.md")) {
            Ok(cli) if cli == SKILL_CLI_REFERENCE => SkillStatus::Current(dir.to_path_buf()),
            _ => SkillStatus::Outdated(dir.to_path_buf()),
        },
        Ok(_) => SkillStatus::Outdated(dir.to_path_buf()),
        Err(_) => SkillStatus::NotInstalled,
    }
}

/// Write the skill this build carries. Only its two files are written, so
/// anything else a user keeps in that folder survives an update.
pub fn install_claude_skill() -> Result<PathBuf> {
    install_skill_into(&claude_skill_dir()?)
}

fn install_skill_into(dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir.join("references")).with_context(|| format!("Cannot create {}", dir.display()))?;
    std::fs::write(dir.join("SKILL.md"), SKILL)?;
    std::fs::write(dir.join("references/cli.md"), SKILL_CLI_REFERENCE)?;
    Ok(dir.to_path_buf())
}

/// A brief to paste into another agent. `installed` is whether `khonsu` is on
/// the PATH, as the dialog already found, so copying it never waits on PATH
/// discovery; without it the brief names the program by its full path.
pub fn agent_prompt_for(installed: bool) -> String {
    let command = match khonsu_program() {
        Some(cli) if !installed => format!("\"{}\"", cli.display()),
        _ => "khonsu".to_string(),
    };
    format!(
        "KhonsuGraph is installed on this machine. Its command, {command}, queries local HawDB \
         graphs in Cypher or PostgreSQL SQL, syncs data sources into them, and checks .page \
         pages; it prints JSON.\n\
         \n\
         - Start with `{command} --help` for the commands.\n\
         - To see what I have open in the KhonsuGraph window: `{command} open --state`.\n\
         - Read the labels, relationship types and properties before writing a query: \
         `{command} schema --db <graph>`.\n\
         - HawDB's Cypher has no labels(), and path variables only with shortestPath; \
         return whole nodes and relationships to get a graph back.\n\
         - To follow a suspected chain within caps: `{command} graph explore --db <graph> --from <node> --to <node>`; \
         check `complete` before treating a missing path as an answer.\n\
         - Validate a page with `{command} page check <file.page> --db <graph>`; \
         answer my comments on it with `{command} page comments <file.page>`.\n\
         - Reads are the default. Answer from the values it returns, check `truncated`, \
         and say which query produced them.\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_installs_its_files_and_keeps_others() {
        let dir = std::env::temp_dir().join(format!("khonsu_skill_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "mine").unwrap();
        std::fs::write(dir.join("SKILL.md"), "an older skill").unwrap();

        assert_eq!(claude_skill_status_in(&dir), SkillStatus::Outdated(dir.clone()));
        install_skill_into(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap(), SKILL);
        assert!(dir.join("references/cli.md").exists());
        assert_eq!(std::fs::read_to_string(dir.join("notes.md")).unwrap(), "mine");
        assert_eq!(claude_skill_status_in(&dir), SkillStatus::Current(dir.clone()));

        // A stale or missing references/cli.md marks the skill outdated even
        // when SKILL.md matches.
        std::fs::write(dir.join("references/cli.md"), "stale cli docs").unwrap();
        assert_eq!(claude_skill_status_in(&dir), SkillStatus::Outdated(dir.clone()));
        std::fs::remove_file(dir.join("references/cli.md")).unwrap();
        assert_eq!(claude_skill_status_in(&dir), SkillStatus::Outdated(dir.clone()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_prompt_names_commands_that_exist() {
        let prompt = agent_prompt_for(true);
        for invocation in [
            "`khonsu --help`",
            "`khonsu open --state`",
            "`khonsu schema --db <graph>`",
            "`khonsu graph explore --db <graph> --from <node> --to <node>`",
            "`khonsu page check <file.page> --db <graph>`",
            "`khonsu page comments <file.page>`",
        ] {
            assert!(prompt.contains(invocation), "missing invocation: {invocation}\n{prompt}");
        }
        // Every backticked `khonsu <subcommand> ...` snippet must start with a
        // real top-level command or `--help`: the CLI itself is asked, and it
        // answers a command it has with its help.
        let mut rest = prompt.as_str();
        let mut checked = 0usize;
        while let Some((_, after)) = rest.split_once('`') {
            let Some((code, tail)) = after.split_once('`') else {
                break;
            };
            rest = tail;
            if let Some(args) = code.strip_prefix("khonsu ") {
                let first = args.split_whitespace().next().unwrap_or("");
                assert!(
                    first == "--help" || khonsu_cli::run([first.into(), "--help".into()]) == 0,
                    "prompt teaches unknown top-level command in `{code}`"
                );
                checked += 1;
            }
        }
        assert!(checked >= 6, "expected at least 6 CLI invocations in prompt, found {checked}");
    }

    #[cfg(unix)]
    #[test]
    fn relinking_replaces_the_old_link() {
        let dir = std::env::temp_dir().join(format!("khonsu_link_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let target = std::env::current_exe().unwrap();
        let link = dir.join("bin/khonsu");
        link_directly(&target, &link).unwrap();
        assert!(same_file(&link, &target));
        link_directly(&target, &link).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn khonsu_is_found_beside_the_executable_and_in_a_bundle() {
        let root = std::env::temp_dir().join(format!("khonsu_program_{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let name = if cfg!(windows) { "khonsu.exe" } else { "khonsu" };

        // Beside the window's executable, as an unpacked folder has it.
        let folder = root.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(khonsu_program_from(&folder.join("khonsugraph")), None);
        std::fs::write(folder.join(name), "").unwrap();
        assert_eq!(khonsu_program_from(&folder.join("khonsugraph")), Some(folder.join(name)));

        // In a macOS bundle's resources, with the executable in `MacOS`.
        let contents = root.join("KhonsuGraph.app/Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::create_dir_all(contents.join("Resources")).unwrap();
        assert_eq!(khonsu_program_from(&contents.join("MacOS/KhonsuGraph")), None);
        std::fs::write(contents.join("Resources").join(name), "").unwrap();
        assert_eq!(khonsu_program_from(&contents.join("MacOS/KhonsuGraph")), Some(contents.join("Resources").join(name)));
        std::fs::remove_dir_all(&root).ok();
    }
}
