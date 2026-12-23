//! Data-source plugins: discovery, running one plugin operation in its own
//! process, and syncing a configured source into a graph.
//!
//! Built-in and third-party plugins go through the same path: a directory with
//! a `khonsu-plugin.json` manifest and an executable speaking
//! [`khonsu_plugin_protocol`]. Built-in plugins are looked up next to the
//! running executable (`plugins/<id>/` or a bare `khonsu-plugin-<id>` binary).

use crate::engine::{Graph, QueryError};
use crate::link::{self, RuleReport};
use crate::merge::{next_sync_stamp, EdgePattern, MergeStats, Merger};
use crate::settings::{self, LastSync, RunStatus, Source, SyncRun};
use crate::{secrets, util};
use khonsu_plugin_protocol::{
    parse_line, Describe, EdgeRecord, Manifest, Message, NodeRecord, Permissions, Request, SyncMode, MANIFEST_FILE,
    PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// The longest line a plugin may send. A longer one fails the sync rather than
/// filling memory.
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;
/// What is kept of one stderr line, for error messages.
const MAX_STDERR_LINE: usize = 4096;
/// The most `describe` or `test` may print.
const MAX_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
/// How long `describe` may take: it says what a plugin is, and needs no network.
const DESCRIBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a connection test may take: long enough for a slow login.
const TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// How long an `analyze` may take: it works on what it was sent, and needs no network.
pub const ANALYZE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// The most findings an `analyze` may send. Past this it fails rather than filling memory.
const MAX_FINDINGS: usize = 100_000;
/// The most an archive may unpack to, and how many entries it may hold.
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 10_000;

/// IDs of plugins shipped with KhonsuGraph.
pub const BUILTIN_PLUGINS: &[&str] = &["csv"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PluginInfo {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub builtin: bool,
}

impl PluginInfo {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// The entry executable: a file in the plugin directory, or, for a bare
    /// command name such as `python3` or `node`, a program on `PATH`.
    pub fn executable(&self) -> PathBuf {
        let entry = &self.manifest.entry[0];
        let mut exe = self.dir.join(entry);
        if cfg!(windows) && exe.extension().is_none() {
            exe.set_extension("exe");
        }
        let bare = !entry.contains(['/', '\\']);
        if !exe.is_file() && bare {
            if let Some(found) = on_path(entry) {
                return found;
            }
        }
        exe
    }

    /// Checks that `entry` refers to an existing executable and, when `entry[0]`
    /// is a bare program found on `PATH` (such as `python3` or `node`), that the
    /// script file named in `entry[1..]` exists inside the plugin folder.
    fn validate_entry(&self) -> Result<(), PluginError> {
        let exe = self.executable();
        if !exe.is_file() {
            return Err(PluginError::Invalid {
                path: exe,
                message: "entry executable not found".into(),
            });
        }
        let mut local = self.dir.join(&self.manifest.entry[0]);
        if cfg!(windows) && local.extension().is_none() {
            local.set_extension("exe");
        }
        if !local.is_file() {
            // A program on PATH: every argument that names a file (it has an
            // extension or a folder in it, and is not a flag) must be in the
            // plugin folder, so `python3 plugin.py` fails at install when
            // `plugin.py` is missing rather than at the first sync.
            let looks_like_file = |arg: &str| !arg.starts_with('-') && (arg.contains(['/', '\\']) || Path::new(arg).extension().is_some());
            for script in self.manifest.entry[1..].iter().filter(|arg| looks_like_file(arg)) {
                let script_path = self.dir.join(script);
                if !script_path.is_file() {
                    return Err(PluginError::Invalid {
                        path: script_path,
                        message: format!("entry script {script:?} not found in the plugin folder"),
                    });
                }
            }
        }
        Ok(())
    }

    /// The one place a plugin's process is made, for every operation, so it is
    /// the one place that refuses a plugin not approved as it is now: nothing
    /// of it runs, and it is sent no configuration or secrets.
    fn command(&self) -> Result<Command, PluginError> {
        require_approved(self)?;
        let mut command = Command::new(self.executable());
        command.args(&self.manifest.entry[1..]).current_dir(&self.dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        Ok(command)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("plugin {0} is not installed")]
    NotFound(String),
    #[error("invalid plugin at {path}: {message}")]
    Invalid { path: PathBuf, message: String },
    #[error("plugin {plugin} failed: {message}")]
    Failed { plugin: String, message: String },
    #[error("sync cancelled")]
    Cancelled,
    #[error("plugin {plugin} needs approval before it runs: {reason}")]
    NotApproved { plugin: String, permissions: Box<Permissions>, reason: String },
    #[error("{0}")]
    Query(#[from] QueryError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

/// Directories searched for built-in plugins, nearest first.
///
/// A test binary is not beside the plugins: Cargo may build it anywhere (its
/// build directory need not be inside `target`), so a test that needs one
/// names the folder Cargo reported in `KHONSU_PLUGIN_PATH`.
fn builtin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(paths) = std::env::var_os("KHONSU_PLUGIN_PATH") {
        dirs.extend(std::env::split_paths(&paths));
    }
    // By its real path too: called through the `khonsu` link in
    // /usr/local/bin, the executable's own folder is where the plugins are.
    let exes = std::env::current_exe().into_iter().flat_map(|exe| {
        let real = exe.canonicalize().ok().filter(|real| *real != exe);
        std::iter::once(exe).chain(real)
    });
    for exe in exes {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            // macOS bundles keep extra binaries in Contents/Resources.
            dirs.push(dir.join("../Resources"));
        }
    }
    dirs
}

pub fn read_manifest(dir: &Path) -> Result<Manifest, PluginError> {
    let path = dir.join(MANIFEST_FILE);
    let bytes = fs::read(&path).map_err(|e| PluginError::Invalid {
        path: path.clone(),
        message: e.to_string(),
    })?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| PluginError::Invalid {
        path: path.clone(),
        message: e.to_string(),
    })?;
    if manifest.entry.is_empty() {
        return Err(PluginError::Invalid {
            path,
            message: "entry is empty".into(),
        });
    }
    if manifest.protocol != PROTOCOL_VERSION {
        return Err(PluginError::Invalid {
            path,
            message: format!("protocol {} is not supported (expected {PROTOCOL_VERSION})", manifest.protocol),
        });
    }
    if !is_valid_id(&manifest.id) {
        return Err(PluginError::Invalid {
            path,
            message: "id must be letters, digits, '-' or '_'".into(),
        });
    }
    if let Some(bad) = manifest.entry.iter().find(|part| leaves_the_folder(part)) {
        return Err(PluginError::Invalid {
            path,
            message: format!("entry {bad:?} points outside the plugin folder"),
        });
    }
    Ok(manifest)
}

pub(crate) fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Collision-free staging/temp name using PID, timestamp nanos, and an atomic counter.
pub(crate) fn unique_temp_name(prefix: &str, suffix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{}-{nanos}-{seq}{suffix}", std::process::id())
}

/// An absolute path, a drive, or a `..` part, on any platform: a manifest is
/// written on one machine and read on another.
fn leaves_the_folder(part: &str) -> bool {
    part.starts_with(['/', '\\']) || part.contains(':') || part.split(['/', '\\']).any(|piece| piece == "..")
}

/// Whether a plugin may run: built in, or approved as it is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Approved,
    /// Never approved.
    NotApproved,
    /// Approved, and its version, permissions or files are different now.
    Changed,
}

/// A hash of everything in a plugin's folder, so that a change to its files
/// needs approval again even under the same version number. It says nothing
/// about a program it finds on `PATH`, such as `python3`.
pub fn identity(plugin: &PluginInfo) -> Result<String, PluginError> {
    let mut hash = Sha256::new();
    hash_folder(&plugin.dir, "", &mut hash)?;
    let digest = hash.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn hash_folder(dir: &Path, prefix: &str, hash: &mut Sha256) -> Result<(), PluginError> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = format!("{prefix}{name}");
        let kind = entry.file_type()?;
        // What an interpreter writes for itself as it runs.
        if name == "__pycache__" || name.ends_with(".pyc") {
            continue;
        }
        hash.update(relative.as_bytes());
        hash.update([0]);
        if kind.is_dir() {
            hash_folder(&entry.path(), &format!("{relative}/"), hash)?;
        } else if kind.is_symlink() {
            // Installing refuses these, so one here was added since.
            hash.update(b"symlink");
            hash.update(fs::read_link(entry.path())?.to_string_lossy().as_bytes());
        } else {
            std::io::copy(&mut fs::File::open(entry.path())?, hash)?;
        }
        hash.update([0]);
    }
    Ok(())
}

pub fn approval_state(plugin: &PluginInfo) -> ApprovalState {
    if plugin.builtin {
        return ApprovalState::Approved;
    }
    let approvals = settings::load_approvals();
    let Some(approval) = approvals.iter().find(|approval| approval.plugin == plugin.id()) else {
        return ApprovalState::NotApproved;
    };
    let same = approval.version == plugin.manifest.version
        && approval.permissions == plugin.manifest.permissions
        && approval.identity.is_some()
        && approval.identity == identity(plugin).ok();
    if same {
        ApprovalState::Approved
    } else {
        ApprovalState::Changed
    }
}

/// Approves a plugin as it is now.
pub fn approve(plugin: &PluginInfo) -> Result<(), PluginError> {
    settings::approve(plugin.id(), &plugin.manifest.version, &plugin.manifest.permissions, &identity(plugin)?)?;
    Ok(())
}

/// Looks a bare command name up on `PATH`, trying `PATHEXT` extensions on Windows.
fn on_path(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    // Windows' WindowsApps folder holds Store install stubs (python3.exe
    // that only prints a hint), not the programs themselves.
    let stub = |dir: &Path| dir.ends_with("Microsoft/WindowsApps");
    std::env::split_paths(&std::env::var_os("PATH")?).filter(|dir| !stub(dir)).find_map(|dir| {
        exts.iter()
            .map(|ext| dir.join(format!("{name}{ext}")))
            .find(|candidate| candidate.is_file())
    })
}

fn find_builtin(id: &str) -> Option<PluginInfo> {
    for base in builtin_dirs() {
        let dir = base.join("plugins").join(id);
        if let Ok(manifest) = read_manifest(&dir) {
            return Some(PluginInfo {
                manifest,
                dir,
                builtin: true,
            });
        }
        let exe_name = format!("khonsu-plugin-{id}{}", std::env::consts::EXE_SUFFIX);
        if base.join(&exe_name).is_file() {
            let probe = PluginInfo {
                manifest: Manifest {
                    id: id.to_string(),
                    name: id.to_string(),
                    version: String::new(),
                    protocol: PROTOCOL_VERSION,
                    entry: vec![exe_name],
                    description: String::new(),
                    permissions: Permissions::default(),
                },
                dir: base.clone(),
                builtin: true,
            };
            // A bare binary describes itself.
            if let Ok(describe) = describe(&probe) {
                let mut manifest = probe.manifest;
                manifest.name = describe.name;
                manifest.version = describe.version;
                manifest.description = describe.description;
                manifest.permissions = describe.permissions;
                return Some(PluginInfo {
                    manifest,
                    dir: base,
                    builtin: true,
                });
            }
        }
    }
    None
}

/// Every plugin available: built-in first, then user-installed ones.
pub fn list() -> Vec<PluginInfo> {
    let mut plugins: Vec<PluginInfo> = BUILTIN_PLUGINS.iter().filter_map(|id| find_builtin(id)).collect();
    if let Ok(entries) = fs::read_dir(settings::plugins_dir()) {
        let mut installed: Vec<PluginInfo> = entries
            .flatten()
            .filter_map(|e| {
                let dir = e.path();
                read_manifest(&dir).ok().map(|manifest| PluginInfo {
                    manifest,
                    dir,
                    builtin: false,
                })
            })
            .filter(|p| !plugins.iter().any(|b| b.id() == p.id()))
            .collect();
        installed.sort_by(|a, b| a.id().cmp(b.id()));
        plugins.extend(installed);
    }
    plugins
}

pub fn find(id: &str) -> Result<PluginInfo, PluginError> {
    list()
        .into_iter()
        .find(|p| p.id() == id)
        .ok_or_else(|| PluginError::NotFound(id.to_string()))
}

/// Installs a plugin from a local directory, or a `.zip` of one, by copying
/// it into the user plugin directory. Returns the installed plugin.
pub fn install(from: &Path) -> Result<PluginInfo, PluginError> {
    install_expecting(from, None)
}

/// [`install`], refusing a plugin that is not the `(id, version)` expected:
/// what a marketplace listed is what gets installed, or nothing does.
pub fn install_expecting(from: &Path, expect: Option<(&str, &str)>) -> Result<PluginInfo, PluginError> {
    if from.is_file() {
        return install_archive(from, expect);
    }
    let manifest = read_manifest(from)?;
    if let Some((id, version)) = expect {
        if manifest.id != id || manifest.version != version {
            return Err(PluginError::Invalid {
                path: from.join(MANIFEST_FILE),
                message: format!("expected {id} {version}, and the package holds {} {}", manifest.id, manifest.version),
            });
        }
    }
    if BUILTIN_PLUGINS.contains(&manifest.id.as_str()) {
        return Err(PluginError::Other(format!("{} is a built-in plugin ID", manifest.id)));
    }
    // Checked in a staging folder, so that a bad plugin leaves the one installed
    // before it in place.
    let plugins = settings::plugins_dir();
    fs::create_dir_all(&plugins)?;
    let staging = plugins.join(unique_temp_name(".install", ""));
    let result = (|| {
        copy_dir(from, &staging)?;
        let staged = PluginInfo {
            manifest: manifest.clone(),
            dir: staging.clone(),
            builtin: false,
        };
        staged.validate_entry()?;
        let dest = plugins.join(&manifest.id);
        let backup = if dest.exists() {
            let backup = plugins.join(unique_temp_name(&format!(".backup-{}", manifest.id), ""));
            fs::rename(&dest, &backup)?;
            Some(backup)
        } else {
            None
        };
        let swapped = (|| -> Result<PluginInfo, PluginError> {
            fs::rename(&staging, &dest)?;
            let installed = PluginInfo {
                manifest: read_manifest(&dest)?,
                dir: dest.clone(),
                builtin: false,
            };
            installed.validate_entry()?;
            Ok(installed)
        })();
        match swapped {
            Ok(installed) => {
                if let Some(backup) = backup {
                    let _ = fs::remove_dir_all(&backup);
                }
                Ok(installed)
            }
            Err(err) => {
                let _ = fs::remove_dir_all(&dest);
                if let Some(backup) = backup {
                    let _ = fs::rename(&backup, &dest);
                }
                Err(err)
            }
        }
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

fn forget_approval(id: &str) -> std::io::Result<()> {
    let path = settings::config_dir().join("approvals.json");
    if !path.exists() {
        return Ok(());
    }
    crate::store::update(&path, |approvals: &mut Vec<settings::Approval>| {
        approvals.retain(|a| a.plugin != id);
        Ok::<_, std::io::Error>(())
    })
    .map(|_| ())
}

pub fn uninstall(id: &str) -> Result<(), PluginError> {
    if !is_valid_id(id) {
        return Err(PluginError::NotFound(id.to_string()));
    }
    let dir = settings::plugins_dir().join(id);
    if !dir.exists() {
        return Err(PluginError::NotFound(id.to_string()));
    }
    fs::remove_dir_all(dir)?;
    let _ = forget_approval(id);
    let _ = crate::marketplace::forget_origin(id);
    Ok(())
}

/// Unpacks a `.zip` holding a plugin folder (the manifest at its top, or in
/// its one top-level folder) and installs that folder.
fn install_archive(archive: &Path, expect: Option<(&str, &str)>) -> Result<PluginInfo, PluginError> {
    let invalid = |message: String| PluginError::Invalid {
        path: archive.to_path_buf(),
        message,
    };
    let mut zip = zip::ZipArchive::new(fs::File::open(archive)?).map_err(|e| invalid(format!("not a zip archive: {e}")))?;
    let staging = settings::plugins_dir().join(unique_temp_name(".unpack", ""));
    fs::create_dir_all(&staging)?;
    let result = (|| {
        unpack(&mut zip, &staging, MAX_ARCHIVE_BYTES, MAX_ARCHIVE_ENTRIES).map_err(|message| match message {
            UnpackError::Refused(message) => invalid(message),
            UnpackError::Io(error) => PluginError::Io(error),
        })?;
        let root = if staging.join(MANIFEST_FILE).is_file() {
            staging.clone()
        } else {
            let folders: Vec<PathBuf> = fs::read_dir(&staging)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            match folders.as_slice() {
                [only] if only.join(MANIFEST_FILE).is_file() => only.clone(),
                _ => return Err(invalid(format!("no {MANIFEST_FILE} at the top of the archive or in its one folder"))),
            }
        };
        install_expecting(&root, expect)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

enum UnpackError {
    Refused(String),
    Io(std::io::Error),
}

impl From<std::io::Error> for UnpackError {
    fn from(error: std::io::Error) -> Self {
        UnpackError::Io(error)
    }
}

/// Unpacks an archive into `staging`, refusing entries that would land outside
/// it, symbolic links, and an archive larger than it says or than the caps.
fn unpack(zip: &mut zip::ZipArchive<fs::File>, staging: &Path, max_bytes: u64, max_entries: usize) -> Result<(), UnpackError> {
    if zip.len() > max_entries {
        return Err(UnpackError::Refused(format!("it holds {} entries, and at most {max_entries} are allowed", zip.len())));
    }
    let mut left = max_bytes;
    {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| UnpackError::Refused(e.to_string()))?;
            // Entries that would land outside the folder (`../`, absolute) are refused.
            let Some(name) = entry.enclosed_name() else {
                return Err(UnpackError::Refused(format!("unsafe path in archive: {}", entry.name())));
            };
            if entry.is_symlink() {
                return Err(UnpackError::Refused(format!("symbolic link in archive: {}", entry.name())));
            }
            let target = staging.join(name);
            if entry.is_dir() {
                fs::create_dir_all(&target)?;
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            // The declared size is the archive's word for it, so count what comes out.
            let mut limited = (&mut entry).take(left + 1);
            let written = std::io::copy(&mut limited, &mut fs::File::create(&target)?)?;
            if written > left {
                return Err(UnpackError::Refused(format!("it unpacks to more than {max_bytes} bytes")));
            }
            left -= written;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o755))?;
            }
        }
    }
    Ok(())
}

/// Copies a plugin folder. A symbolic link is refused: following it would copy
/// in whatever it points at.
fn copy_dir(from: &Path, to: &Path) -> Result<(), PluginError> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(PluginError::Invalid {
                path: entry.path(),
                message: "a plugin folder may not hold symbolic links".into(),
            });
        }
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Reads one line of at most `max` bytes without holding more than that.
/// `Ok(None)` at the end of the stream. `Ok(Some(Err(())))` when the line was
/// longer, with the rest skipped if `truncate` and otherwise left unread.
#[allow(clippy::type_complexity)]
fn read_line_capped(reader: &mut impl BufRead, max: usize, truncate: bool) -> std::io::Result<Option<Result<String, ()>>> {
    let mut line = Vec::new();
    let mut read_any = false;
    let mut too_long = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            break;
        }
        read_any = true;
        let (take, found) = match available.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at, true),
            None => (available.len(), false),
        };
        let room = max.saturating_sub(line.len());
        line.extend_from_slice(&available[..take.min(room)]);
        too_long |= take > room;
        reader.consume(take + usize::from(found));
        if found {
            break;
        }
        if too_long && !truncate {
            return Ok(Some(Err(())));
        }
    }
    if !read_any {
        return Ok(None);
    }
    if too_long && !truncate {
        return Ok(Some(Err(())));
    }
    while line.last() == Some(&b'\r') {
        line.pop();
    }
    // Not valid UTF-8 is a mistake to report, not a reason to stop reading.
    Ok(Some(Ok(String::from_utf8_lossy(&line).into_owned())))
}

/// Collects the last lines a plugin wrote to stderr, for error messages, and
/// lets the caller join the drainer thread before assembling a failure.
struct StderrDrain {
    tail: Arc<Mutex<VecDeque<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StderrDrain {
    fn start(child: &mut Child) -> Self {
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let handle = child.stderr.take().map(|stderr| {
            let tail = Arc::clone(&tail);
            thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                while let Ok(Some(line)) = read_line_capped(&mut reader, MAX_STDERR_LINE, true) {
                    let mut tail = tail.lock().unwrap();
                    tail.push_back(line.unwrap_or_default());
                    if tail.len() > 20 {
                        tail.pop_front();
                    }
                }
            })
        });
        Self { tail, handle }
    }

    /// Joins the stderr drainer thread (call after `child.wait()`) and returns
    /// the captured trailing lines. A program the plugin started can keep
    /// stderr open after the plugin has gone, so the wait is bounded.
    fn finish(&mut self) -> Vec<String> {
        if let Some(handle) = self.handle.take() {
            join_briefly(handle);
        }
        self.tail.lock().unwrap().iter().cloned().collect()
    }
}

/// Joins a helper thread of a plugin's process, waiting at most a moment: one
/// blocked on a pipe a grandchild still holds is left to finish on its own.
fn join_briefly(handle: thread::JoinHandle<()>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !handle.is_finished() && std::time::Instant::now() < deadline {
        thread::sleep(std::time::Duration::from_millis(5));
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
}

fn failure(plugin: &PluginInfo, message: String, stderr: &[String]) -> PluginError {
    // Plugins often print the same error to stderr; show it once.
    let tail: Vec<String> = stderr.iter().filter(|line| line.trim() != message.trim()).cloned().collect();
    let message = if tail.is_empty() {
        message
    } else {
        format!("{message}\n{}", tail.join("\n"))
    };
    PluginError::Failed {
        plugin: plugin.id().to_string(),
        message,
    }
}

fn wait_within(child: &mut Child, deadline: std::time::Instant) -> std::io::Result<Option<std::process::ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
            return Ok(None);
        };
        thread::sleep(left.min(std::time::Duration::from_millis(10)));
    }
}

/// What a plugin says about itself. This runs it, so it needs approval like
/// any other operation: what an unapproved plugin declares is in its manifest.
pub fn describe(plugin: &PluginInfo) -> Result<Describe, PluginError> {
    describe_within(plugin, DESCRIBE_TIMEOUT)
}

fn describe_within(plugin: &PluginInfo, timeout: std::time::Duration) -> Result<Describe, PluginError> {
    let failed = |message: String| PluginError::Failed {
        plugin: plugin.id().to_string(),
        message,
    };
    let deadline = std::time::Instant::now() + timeout;
    let mut child = plugin
        .command()?
        .arg("describe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(format!("cannot start {}: {e}", plugin.executable().display())))?;
    let mut stderr = StderrDrain::start(&mut child);
    let stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        let read = stdout.take(MAX_OUTPUT_BYTES + 1).read_to_end(&mut text);
        let _ = tx.send(read.map(|_| text));
    });
    let Ok(read) = rx.recv_timeout(timeout) else {
        let _ = child.kill();
        let _ = child.wait();
        let stderr_lines = stderr.finish();
        return Err(failure(plugin, format!("describe took more than {} seconds", timeout.as_secs()), &stderr_lines));
    };
    let text = read?;
    if text.len() as u64 > MAX_OUTPUT_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        let stderr_lines = stderr.finish();
        return Err(failure(plugin, format!("describe output was longer than {MAX_OUTPUT_BYTES} bytes"), &stderr_lines));
    }
    let Some(status) = wait_within(&mut child, deadline)? else {
        let _ = child.kill();
        let _ = child.wait();
        let stderr_lines = stderr.finish();
        return Err(failure(plugin, format!("describe took more than {} seconds", timeout.as_secs()), &stderr_lines));
    };
    let stderr_lines = stderr.finish();
    if !status.success() {
        return Err(failure(plugin, format!("describe exited ({status})"), &stderr_lines));
    }
    for line in String::from_utf8_lossy(&text).lines() {
        if let Some(Ok(Message::Describe(describe))) = parse_line(line) {
            return Ok(describe);
        }
    }
    Err(failure(plugin, "no describe message".into(), &stderr_lines))
}

fn spawn(plugin: &PluginInfo, operation: &str, request: &Request) -> Result<(Child, thread::JoinHandle<()>), PluginError> {
    let mut line = serde_json::to_vec(request).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut child = plugin
        .command()?
        .arg(operation)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PluginError::Failed {
            plugin: plugin.id().to_string(),
            message: format!("cannot start {}: {e}", plugin.executable().display()),
        })?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    // Write stdin on a dedicated thread so large payloads cannot deadlock with
    // unread stdout/stderr pipes before draining begins.
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(&line);
    });
    Ok((child, writer))
}

pub fn test(plugin: &PluginInfo, request: &Request) -> Result<(bool, String), PluginError> {
    test_within(plugin, request, TEST_TIMEOUT)
}

fn test_within(plugin: &PluginInfo, request: &Request, timeout: std::time::Duration) -> Result<(bool, String), PluginError> {
    let deadline = std::time::Instant::now() + timeout;
    let (mut child, stdin_writer) = spawn(plugin, "test", request)?;
    let mut stderr = StderrDrain::start(&mut child);
    let out = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        let read = out.take(MAX_OUTPUT_BYTES + 1).read_to_end(&mut text);
        let _ = tx.send(read.map(|_| text));
    });
    // A plugin that never answers, or keeps its output open after it has, is
    // ended rather than waited on.
    let Ok(read) = rx.recv_timeout(timeout) else {
        let _ = child.kill();
        let _ = child.wait();
        join_briefly(stdin_writer);
        let stderr_lines = stderr.finish();
        return Err(scrub_error(
            failure(plugin, format!("test took more than {} seconds", timeout.as_secs()), &stderr_lines),
            &request.secrets,
        ));
    };
    let stdout = read?;
    if stdout.len() as u64 > MAX_OUTPUT_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        join_briefly(stdin_writer);
        let stderr_lines = stderr.finish();
        return Err(scrub_error(
            failure(plugin, format!("test output was longer than {MAX_OUTPUT_BYTES} bytes"), &stderr_lines),
            &request.secrets,
        ));
    }
    let Some(status) = wait_within(&mut child, deadline)? else {
        let _ = child.kill();
        let _ = child.wait();
        join_briefly(stdin_writer);
        let stderr_lines = stderr.finish();
        return Err(scrub_error(
            failure(plugin, format!("test took more than {} seconds", timeout.as_secs()), &stderr_lines),
            &request.secrets,
        ));
    };
    join_briefly(stdin_writer);
    let stderr_lines = stderr.finish();
    for line in String::from_utf8_lossy(&stdout).lines() {
        match parse_line(line) {
            Some(Ok(Message::TestResult { ok: true, message })) => {
                if !status.success() {
                    return Err(scrub_error(
                        failure(plugin, format!("test exited ({status})"), &stderr_lines),
                        &request.secrets,
                    ));
                }
                return Ok((true, scrub(&message, &request.secrets)));
            }
            Some(Ok(Message::TestResult { ok: false, message })) => return Ok((false, scrub(&message, &request.secrets))),
            Some(Ok(Message::Error { message })) => return Ok((false, scrub(&message, &request.secrets))),
            _ => {}
        }
    }
    let reason = if status.success() {
        "no test result".into()
    } else {
        format!("test exited ({status}) without a result")
    };
    Err(scrub_error(failure(plugin, reason, &stderr_lines), &request.secrets))
}

/// What happens during a sync, for progress display.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncEvent {
    Progress {
        message: String,
        current: Option<u64>,
        total: Option<u64>,
    },
    Log {
        level: String,
        message: String,
    },
    Counts {
        nodes: u64,
        edges: u64,
    },
}

/// Runs `sync` and hands each record to `on_record`. Terminates the plugin
/// when `cancel` is set. Returns the reported cursor, if any.
/// How a plugin finished a sync it did finish.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncEnd {
    pub cursor: Option<serde_json::Value>,
    /// False when the plugin said part of the source was not enumerated.
    pub complete: bool,
    pub gaps: Vec<String>,
}

pub fn run_sync(
    plugin: &PluginInfo,
    request: &Request,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(SyncEvent),
    mut on_record: impl FnMut(Record) -> Result<(), PluginError>,
) -> Result<SyncEnd, PluginError> {
    enum LoopError {
        Cancelled,
        Failed(String),
        Other(PluginError),
    }

    let (mut child, stdin_writer) = spawn(plugin, "sync", request)?;
    let mut stderr = StderrDrain::start(&mut child);
    let stdout = child.stdout.take().expect("stdout is piped");

    // Read on a thread so cancellation does not wait for the next line. The queue
    // is short because each line in it can be as long as the cap.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<String, ()>>(64);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        while let Ok(Some(line)) = read_line_capped(&mut reader, MAX_LINE_BYTES, false) {
            let too_long = line.is_err();
            if tx.send(line).is_err() || too_long {
                break;
            }
        }
    });

    let mut cursor = None;
    let mut done = false;
    let (mut complete, mut gaps) = (true, Vec::new());
    let (mut nodes, mut edges) = (0u64, 0u64);
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break Err(LoopError::Cancelled);
        }
        let line = match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(Ok(line)) => line,
            Ok(Err(())) => {
                let _ = child.kill();
                break Err(LoopError::Failed(format!("a line of output was longer than {MAX_LINE_BYTES} bytes")));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
        };
        let message = match parse_line(&line) {
            None => continue,
            Some(Ok(message)) => message,
            Some(Err(err)) => {
                let _ = child.kill();
                let shown: String = line.chars().take(200).collect();
                break Err(LoopError::Failed(format!("invalid output line: {err}: {shown}")));
            }
        };
        let step = match message {
            Message::Node(node) => {
                nodes += 1;
                on_record(Record::Node(node))
            }
            Message::Edge(edge) => {
                edges += 1;
                on_record(Record::Edge(edge))
            }
            Message::Progress { message, current, total } => {
                on_event(SyncEvent::Progress { message, current, total });
                Ok(())
            }
            Message::Log { level, message } => {
                on_event(SyncEvent::Log { level, message });
                Ok(())
            }
            Message::Cursor { value } => {
                cursor = Some(value);
                Ok(())
            }
            Message::Done { complete: whole, gaps: missing, .. } => {
                done = true;
                complete = whole;
                gaps = missing;
                Ok(())
            }
            Message::Error { message } => {
                let _ = child.kill();
                break Err(LoopError::Failed(message));
            }
            Message::Describe(_) | Message::TestResult { .. } | Message::Finding(_) | Message::AnalysisDone { .. } => Ok(()),
        };
        if let Err(err) = step {
            let _ = child.kill();
            break Err(LoopError::Other(err));
        }
        if (nodes + edges) % 500 == 0 && nodes + edges > 0 {
            on_event(SyncEvent::Counts { nodes, edges });
        }
    };
    drop(rx);
    let status = child.wait()?;
    join_briefly(stdin_writer);
    let stderr_lines = stderr.finish();
    match result {
        Ok(()) => {}
        Err(LoopError::Cancelled) => return Err(PluginError::Cancelled),
        Err(LoopError::Failed(message)) => return Err(failure(plugin, message, &stderr_lines)),
        Err(LoopError::Other(err)) => return Err(err),
    }
    if !done {
        return Err(failure(
            plugin,
            format!("plugin exited ({status}) without reporting done; records already written are kept and the next sync reconciles them"),
            &stderr_lines,
        ));
    }
    if !status.success() {
        return Err(failure(
            plugin,
            format!("plugin exited ({status}) after reporting done; records already written are kept and the next sync reconciles them"),
            &stderr_lines,
        ));
    }
    on_event(SyncEvent::Counts { nodes, edges });
    Ok(SyncEnd { cursor, complete, gaps })
}

#[derive(Debug, Clone)]
pub enum Record {
    Node(NodeRecord),
    Edge(EdgeRecord),
}

/// Counts and samples of what a sync would write, without writing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Preview {
    pub nodes: u64,
    pub edges: u64,
    pub labels: BTreeMap<String, u64>,
    pub relationship_types: BTreeMap<String, u64>,
    pub sample_nodes: Vec<NodeRecord>,
    pub sample_edges: Vec<EdgeRecord>,
}

const SAMPLES: usize = 8;

pub fn preview(plugin: &PluginInfo, request: &Request, cancel: &AtomicBool, on_event: impl FnMut(SyncEvent)) -> Result<Preview, PluginError> {
    let mut preview = Preview::default();
    let secrets = request.secrets.clone();
    let mut on_event = on_event;
    let scrubbed_events = |event: SyncEvent| on_event(scrub_event(event, &secrets));
    run_sync(plugin, request, cancel, scrubbed_events, |record| {
        match record {
            Record::Node(node) => {
                preview.nodes += 1;
                let label = scrub(&node.label, &secrets);
                *preview.labels.entry(label).or_default() += 1;
                if preview.sample_nodes.len() < SAMPLES {
                    preview.sample_nodes.push(scrub_node(node, &secrets));
                }
            }
            Record::Edge(edge) => {
                preview.edges += 1;
                let rel_type = scrub(&edge.rel_type, &secrets);
                *preview.relationship_types.entry(rel_type).or_default() += 1;
                if preview.sample_edges.len() < SAMPLES {
                    preview.sample_edges.push(scrub_edge(edge, &secrets));
                }
            }
        }
        Ok(())
    })
    .map_err(|error| scrub_error(error, &request.secrets))?;
    Ok(preview)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncReport {
    pub source: String,
    pub mode: SyncMode,
    pub received_nodes: u64,
    pub received_edges: u64,
    pub merge: MergeStats,
    pub elapsed_ms: u64,
    /// This sync as kept on the source. `status` says whether it was complete.
    pub run: SyncRun,
    /// What the graph's link rules came to once the records were in; empty
    /// when it has none. See [`crate::link`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<RuleReport>,
}

/// Builds the request a source sends to its plugin, secrets included.
pub fn request_for(source: &Source, mode: SyncMode) -> Result<Request, PluginError> {
    Ok(Request {
        protocol: PROTOCOL_VERSION,
        config: source.config.clone(),
        secrets: secrets::load_all(&source.id, &source.secret_keys).map_err(PluginError::Other)?,
        mode,
        cursor: match mode {
            SyncMode::Incremental => source.cursor.clone(),
            SyncMode::Full => None,
        },
    })
}

/// Refuses a plugin that has not been approved as it is now.
pub fn require_approved(plugin: &PluginInfo) -> Result<(), PluginError> {
    match approval_state(plugin) {
        ApprovalState::Approved => Ok(()),
        state => {
            let reason = if state == ApprovalState::Changed {
                "its version, permissions or files have changed since it was approved"
            } else {
                "it has not been approved"
            };
            Err(PluginError::NotApproved {
                plugin: plugin.id().to_string(),
                permissions: Box::new(plugin.manifest.permissions.clone()),
                reason: reason.into(),
            })
        }
    }
}

/// How an `analyze` ended.
#[derive(Debug)]
pub(crate) struct AnalysisEnd {
    pub findings: Vec<khonsu_plugin_protocol::FindingRecord>,
    pub subjects: u64,
}

/// Runs `analyze`, sending `request` on a thread so that a plugin that writes
/// before it reads cannot wedge the host. The plugin is ended when `cancel` is
/// set, after `timeout`, or when its output passes the limits a sync has.
pub(crate) fn run_analyze(
    plugin: &PluginInfo,
    request: &khonsu_plugin_protocol::AnalyzeRequest,
    cancel: &AtomicBool,
    timeout: std::time::Duration,
    mut on_event: impl FnMut(SyncEvent),
) -> Result<AnalysisEnd, PluginError> {
    enum LoopError {
        Cancelled,
        Failed(String),
    }

    let mut line = serde_json::to_vec(request).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut child = plugin
        .command()?
        .arg("analyze")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PluginError::Failed {
            plugin: plugin.id().to_string(),
            message: format!("cannot start {}: {e}", plugin.executable().display()),
        })?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdin_writer = thread::spawn(move || {
        // A plugin that exits without reading is reported by what follows.
        let _ = stdin.write_all(&line);
    });
    let mut stderr = StderrDrain::start(&mut child);
    let stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<String, ()>>(64);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        while let Ok(Some(line)) = read_line_capped(&mut reader, MAX_LINE_BYTES, false) {
            let too_long = line.is_err();
            if tx.send(line).is_err() || too_long {
                break;
            }
        }
    });

    let started = std::time::Instant::now();
    let mut findings = Vec::new();
    let mut subjects = None;
    let result = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break Err(LoopError::Cancelled);
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            break Err(LoopError::Failed(format!("the analysis took more than {} seconds", timeout.as_secs())));
        }
        let line = match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(Ok(line)) => line,
            Ok(Err(())) => {
                let _ = child.kill();
                break Err(LoopError::Failed(format!("a line of output was longer than {MAX_LINE_BYTES} bytes")));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
        };
        match parse_line(&line) {
            None => {}
            Some(Err(err)) => {
                let _ = child.kill();
                let shown: String = line.chars().take(200).collect();
                break Err(LoopError::Failed(format!("invalid output line: {err}: {shown}")));
            }
            Some(Ok(Message::Finding(_))) if findings.len() >= MAX_FINDINGS => {
                let _ = child.kill();
                break Err(LoopError::Failed(format!("it sent more than {MAX_FINDINGS} findings")));
            }
            Some(Ok(Message::Finding(finding))) => findings.push(*finding),
            Some(Ok(Message::AnalysisDone { subjects: seen })) => subjects = Some(seen),
            Some(Ok(Message::Progress { message, current, total })) => on_event(SyncEvent::Progress { message, current, total }),
            Some(Ok(Message::Log { level, message })) => on_event(SyncEvent::Log { level, message }),
            Some(Ok(Message::Error { message })) => {
                let _ = child.kill();
                break Err(LoopError::Failed(message));
            }
            Some(Ok(_)) => {}
        }
    };
    drop(rx);
    let status = child.wait()?;
    join_briefly(stdin_writer);
    let stderr_lines = stderr.finish();
    match result {
        Ok(()) => {}
        Err(LoopError::Cancelled) => return Err(PluginError::Cancelled),
        Err(LoopError::Failed(message)) => return Err(failure(plugin, message, &stderr_lines)),
    }
    let Some(subjects) = subjects else {
        return Err(failure(plugin, format!("plugin exited ({status}) without finishing the analysis"), &stderr_lines));
    };
    if !status.success() {
        return Err(failure(plugin, format!("plugin exited ({status}) after finishing the analysis"), &stderr_lines));
    }
    Ok(AnalysisEnd { findings, subjects })
}

/// Syncs a configured source into `graph`, then records the outcome in the
/// source's settings. The plugin's declared permissions must be approved.
pub fn sync_source(
    graph: &mut Graph,
    source: &Source,
    mode: SyncMode,
    cancel: &AtomicBool,
    on_event: impl FnMut(SyncEvent),
) -> Result<SyncReport, PluginError> {
    sync_source_with(graph, source, mode, false, cancel, on_event)
}

/// [`sync_source`], and with `append` nothing the source no longer has is
/// removed: what it sends is added to or updates what it sent before. For a
/// source whose files hold only what is new since the last sync.
pub fn sync_source_with(
    graph: &mut Graph,
    source: &Source,
    mode: SyncMode,
    append: bool,
    cancel: &AtomicBool,
    on_event: impl FnMut(SyncEvent),
) -> Result<SyncReport, PluginError> {
    let plugin = find(&source.plugin)?;
    // Before anything of it runs, `describe` included.
    require_approved(&plugin)?;
    let describe = describe(&plugin)?;
    let mode = if mode == SyncMode::Incremental && !describe.supports_incremental {
        SyncMode::Full
    } else {
        mode
    };
    let request = request_for(source, mode)?;
    let existed_before = settings::load_sources().iter().any(|s| s.id == source.id);
    let started = std::time::Instant::now();
    let synced_at = next_sync_stamp(graph, &source.id, util::unix_now() as i64)?;
    let plugin_tag = format!("{}@{}", plugin.id(), describe.version);
    let mut merger = Merger::new(graph, &source.id, &plugin_tag, synced_at);
    let (mut received_nodes, mut received_edges) = (0, 0);
    let secret_values = request.secrets.clone();
    let mut on_event = on_event;
    let scrubbed_events = |event: SyncEvent| on_event(scrub_event(event, &secret_values));
    let outcome = run_sync(&plugin, &request, cancel, scrubbed_events, |record| {
        match record {
            Record::Node(node) => {
                received_nodes += 1;
                merger.add_node(node)?;
            }
            Record::Edge(edge) => {
                received_edges += 1;
                merger.add_edge(edge);
            }
        }
        Ok(())
    })
    .and_then(|end| {
        // Only a source enumerated whole can say that something has gone.
        let (merge, patterns) = merger.finish(!append && mode == SyncMode::Full && end.complete, &source.patterns)?;
        Ok((end, merge, patterns))
    })
    .map(|(end, mut merge, patterns)| {
        // The records are in whatever becomes of the links between them.
        let links = link_records(graph).unwrap_or_else(|why| {
            merge.warnings.push(format!("the records are synced, but not linked to other sources': {why}"));
            Vec::new()
        });
        (end, merge, patterns, links)
    });

    // Re-read sources.json under lock and merge only sync state fields so
    // concurrent edits (or deletion) of the source's config/name are preserved.
    let sources_path = settings::config_dir().join("sources.json");
    let (report, _) = crate::store::update(&sources_path, |sources: &mut Vec<Source>| -> Result<Result<SyncReport, PluginError>, std::io::Error> {
        let existing = sources.iter_mut().find(|s| s.id == source.id);
        let number = existing
            .as_deref()
            .unwrap_or(source)
            .last_run()
            .map_or(1, |run| run.number + 1);
        let make_run = |status: RunStatus, removals_applied: bool, cursor_advanced: bool, gaps: Vec<String>, message: String| SyncRun {
            run_id: format!("{}#{number}", source.id),
            number,
            mode,
            started_at: synced_at as u64,
            ended_at: util::unix_now(),
            status,
            plugin: plugin_tag.clone(),
            received_nodes,
            received_edges,
            removals_applied,
            cursor_advanced,
            gaps,
            message,
        };
        match outcome {
            Ok((end, merge, patterns, links)) => {
                // A partial sync may have missed changes before its cursor, so the
                // next one starts from the same place.
                let advanced = end.complete && end.cursor.is_some();
                let gaps: Vec<String> = end.gaps.iter().map(|gap| scrub(gap, &request.secrets)).collect();
                let status = if end.complete { RunStatus::Complete } else { RunStatus::Partial };
                let last_sync = LastSync {
                    at: synced_at as u64,
                    ok: end.complete,
                    nodes: merge.nodes_written,
                    edges: merge.edges_written,
                    message: gaps.join("; "),
                };
                let this_run = make_run(status, !append && mode == SyncMode::Full && end.complete, advanced, gaps, String::new());
                if let Some(target) = existing {
                    if advanced {
                        target.cursor = end.cursor;
                    }
                    let mut all: Vec<EdgePattern> = target.patterns.clone();
                    all.extend(patterns);
                    all.sort();
                    all.dedup();
                    target.patterns = all;
                    target.last_sync = Some(last_sync);
                    target.push_run(this_run.clone());
                } else if !existed_before {
                    let mut inserted = source.clone();
                    if advanced {
                        inserted.cursor = end.cursor;
                    }
                    let mut all: Vec<EdgePattern> = inserted.patterns.clone();
                    all.extend(patterns);
                    all.sort();
                    all.dedup();
                    inserted.patterns = all;
                    inserted.last_sync = Some(last_sync);
                    inserted.push_run(this_run.clone());
                    sources.push(inserted);
                }
                Ok(Ok(SyncReport {
                    source: source.id.clone(),
                    mode,
                    received_nodes,
                    received_edges,
                    merge,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    run: this_run,
                    links,
                }))
            }
            Err(err) => {
                let message = scrub(&err.to_string(), &request.secrets);
                let last_sync = LastSync {
                    at: synced_at as u64,
                    ok: false,
                    nodes: 0,
                    edges: 0,
                    message: message.clone(),
                };
                let status = if matches!(err, PluginError::Cancelled) { RunStatus::Cancelled } else { RunStatus::Failed };
                let this_run = make_run(status, false, false, Vec::new(), message);
                if let Some(target) = existing {
                    target.last_sync = Some(last_sync);
                    target.push_run(this_run);
                } else if !existed_before {
                    let mut inserted = source.clone();
                    inserted.last_sync = Some(last_sync);
                    inserted.push_run(this_run);
                    sources.push(inserted);
                }
                Ok(Err(scrub_error(err, &request.secrets)))
            }
        }
    })?;
    report
}

/// Applies the graph's link rules. Without any, nothing is read.
fn link_records(graph: &mut Graph) -> Result<Vec<RuleReport>, String> {
    let rules = link::rules_of(graph.path()).map_err(|err| err.to_string())?;
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    graph.apply_links(&rules).map_err(|err| err.message)
}

fn collect_secret_tokens(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) => {}
        serde_json::Value::String(s) => {
            if !s.is_empty() {
                out.push(s.clone());
            }
        }
        serde_json::Value::Number(n) => {
            out.push(n.to_string());
        }
        serde_json::Value::Array(items) => {
            if !items.is_empty() {
                if let Ok(serialized) = serde_json::to_string(value) {
                    out.push(serialized);
                }
            }
            for item in items {
                collect_secret_tokens(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            if !map.is_empty() {
                if let Ok(serialized) = serde_json::to_string(value) {
                    out.push(serialized);
                }
            }
            for item in map.values() {
                collect_secret_tokens(item, out);
            }
        }
    }
}

/// `text` with any secret value this source holds masked: what a plugin says
/// is kept in settings and shown to people.
fn scrub(text: &str, secrets: &serde_json::Map<String, serde_json::Value>) -> String {
    if secrets.is_empty() {
        return text.to_string();
    }
    let mut tokens = Vec::new();
    for value in secrets.values() {
        collect_secret_tokens(value, &mut tokens);
    }
    if tokens.is_empty() {
        return text.to_string();
    }
    tokens.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    tokens.dedup();
    tokens.into_iter().fold(text.to_string(), |acc, secret| acc.replace(&secret, "[redacted]"))
}

fn scrub_value(value: serde_json::Value, secrets: &serde_json::Map<String, serde_json::Value>) -> serde_json::Value {
    if secrets.is_empty() {
        return value;
    }
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(scrub(&s, secrets)),
        serde_json::Value::Number(n) => {
            let raw = n.to_string();
            let scrubbed = scrub(&raw, secrets);
            if scrubbed != raw {
                serde_json::Value::String(scrubbed)
            } else {
                serde_json::Value::Number(n)
            }
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(|v| scrub_value(v, secrets)).collect()),
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| (scrub(&k, secrets), scrub_value(v, secrets)))
                .collect(),
        ),
        other => other,
    }
}

fn scrub_node(mut node: NodeRecord, secrets: &serde_json::Map<String, serde_json::Value>) -> NodeRecord {
    if secrets.is_empty() {
        return node;
    }
    node.id = scrub(&node.id, secrets);
    node.label = scrub(&node.label, secrets);
    node.properties = node
        .properties
        .into_iter()
        .map(|(k, v)| (scrub(&k, secrets), scrub_value(v, secrets)))
        .collect();
    node
}

fn scrub_edge(mut edge: EdgeRecord, secrets: &serde_json::Map<String, serde_json::Value>) -> EdgeRecord {
    if secrets.is_empty() {
        return edge;
    }
    edge.id = scrub(&edge.id, secrets);
    edge.source = scrub(&edge.source, secrets);
    edge.target = scrub(&edge.target, secrets);
    edge.rel_type = scrub(&edge.rel_type, secrets);
    edge.properties = edge
        .properties
        .into_iter()
        .map(|(k, v)| (scrub(&k, secrets), scrub_value(v, secrets)))
        .collect();
    edge
}

fn scrub_event(event: SyncEvent, secrets: &serde_json::Map<String, serde_json::Value>) -> SyncEvent {
    match event {
        SyncEvent::Progress { message, current, total } => SyncEvent::Progress { message: scrub(&message, secrets), current, total },
        SyncEvent::Log { level, message } => SyncEvent::Log { level, message: scrub(&message, secrets) },
        other => other,
    }
}

/// An error as it may be shown: what a plugin said can repeat a secret.
fn scrub_error(error: PluginError, secrets: &serde_json::Map<String, serde_json::Value>) -> PluginError {
    match error {
        PluginError::Failed { plugin, message } => PluginError::Failed {
            plugin,
            message: scrub(&message, secrets),
        },
        PluginError::Other(message) => PluginError::Other(scrub(&message, secrets)),
        other => other,
    }
}

#[cfg(test)]
pub(crate) static CONFIG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_a_plugin_caused_is_masked_too() {
        let secrets = serde_json::json!({"key": "abc123"}).as_object().unwrap().clone();
        let error = PluginError::Failed { plugin: "p".into(), message: "denied abc123".into() };
        assert_eq!(scrub_error(error, &secrets).to_string(), "plugin p failed: denied [redacted]");
        let event = scrub_event(SyncEvent::Log { level: "warn".into(), message: "abc123".into() }, &secrets);
        assert_eq!(event, SyncEvent::Log { level: "warn".into(), message: "[redacted]".into() });
    }

    #[test]
    fn an_entry_may_not_leave_the_plugin_folder_on_any_platform() {
        for bad in ["../evil", "bin/../../evil", "..\\evil", "/usr/bin/evil", "\\\\host\\share", "C:\\evil", "c:evil"] {
            assert!(leaves_the_folder(bad), "{bad}");
        }
        for fine in ["plugin", "bin/plugin", "bin\\plugin.exe", "python3", "plugin.py", "--flag", "a..b"] {
            assert!(!leaves_the_folder(fine), "{fine}");
        }
    }

    #[test]
    fn a_long_line_is_refused_or_cut_without_being_held() {
        use std::io::Cursor;
        let text = format!("short\n{}\nafter\r\n", "x".repeat(100));

        // Refused: the stream stops at the long line.
        let mut reader = BufReader::with_capacity(8, Cursor::new(text.clone()));
        assert_eq!(read_line_capped(&mut reader, 10, false).unwrap(), Some(Ok("short".to_string())));
        assert_eq!(read_line_capped(&mut reader, 10, false).unwrap(), Some(Err(())));

        // Cut: stderr keeps the start, and goes on to the next line.
        let mut reader = BufReader::with_capacity(8, Cursor::new(text));
        assert_eq!(read_line_capped(&mut reader, 10, true).unwrap(), Some(Ok("short".to_string())));
        assert_eq!(read_line_capped(&mut reader, 10, true).unwrap(), Some(Ok("x".repeat(10))));
        assert_eq!(read_line_capped(&mut reader, 10, true).unwrap(), Some(Ok("after".to_string())));
        assert_eq!(read_line_capped(&mut reader, 10, true).unwrap(), None);

        // Exactly the cap is not too long, and bytes that are not UTF-8 do not stop it.
        let mut reader = BufReader::new(Cursor::new(b"0123456789\n\xff\n".to_vec()));
        assert_eq!(read_line_capped(&mut reader, 10, false).unwrap(), Some(Ok("0123456789".to_string())));
        assert_eq!(read_line_capped(&mut reader, 10, false).unwrap(), Some(Ok("\u{fffd}".to_string())));
    }

    #[test]
    fn an_archive_over_its_caps_is_refused_and_its_declared_size_is_not_trusted() {
        use std::io::Write;
        let base = std::env::var_os("KHONSU_TEST_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap());
        fs::create_dir_all(&base).unwrap();
        let dir = tempfile::tempdir_in(base).unwrap();
        let path = dir.path().join("big.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in ["a.bin", "b.bin"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(&vec![0u8; 100_000]).unwrap();
        }
        writer.finish().unwrap();
        let open = || zip::ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let refused = |result: Result<(), UnpackError>| match result {
            Err(UnpackError::Refused(message)) => message,
            Err(UnpackError::Io(error)) => panic!("{error}"),
            Ok(()) => panic!("should be refused"),
        };

        let staging = dir.path().join("a");
        fs::create_dir_all(&staging).unwrap();
        assert!(refused(unpack(&mut open(), &staging, 150_000, 100)).contains("150000"));
        let staging = dir.path().join("b");
        fs::create_dir_all(&staging).unwrap();
        assert!(refused(unpack(&mut open(), &staging, u64::MAX - 1, 1)).contains("2 entries"));
        let staging = dir.path().join("c");
        fs::create_dir_all(&staging).unwrap();
        assert!(unpack(&mut open(), &staging, 200_000, 2).is_ok(), "exactly the caps fit");
    }

    #[test]
    fn a_plugin_folder_hashes_by_what_it_holds() {
        let base = std::env::var_os("KHONSU_TEST_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap());
        fs::create_dir_all(&base).unwrap();
        let dir = tempfile::tempdir_in(base).unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        fs::write(dir.path().join("plugin.py"), "print()").unwrap();
        fs::write(dir.path().join("lib/util.py"), "x = 1").unwrap();
        let info = PluginInfo { dir: dir.path().to_path_buf(), ..plugin_with_entry("python3") };
        let first = identity(&info).unwrap();
        assert_eq!(first.len(), 64);
        assert_eq!(identity(&info).unwrap(), first);

        // What an interpreter writes as it runs does not need approval again.
        fs::create_dir_all(dir.path().join("__pycache__")).unwrap();
        fs::write(dir.path().join("__pycache__/util.pyc"), "compiled").unwrap();
        assert_eq!(identity(&info).unwrap(), first);

        // A changed, added or renamed file does, however deep.
        fs::write(dir.path().join("lib/util.py"), "x = 2").unwrap();
        let changed = identity(&info).unwrap();
        assert_ne!(changed, first);
        fs::write(dir.path().join("lib/extra.py"), "").unwrap();
        let added = identity(&info).unwrap();
        assert_ne!(added, changed);
        fs::rename(dir.path().join("lib/extra.py"), dir.path().join("lib/other.py")).unwrap();
        assert_ne!(identity(&info).unwrap(), added);
    }

    #[test]
    fn a_secret_a_plugin_repeats_is_masked_before_it_is_kept() {
        let secrets = serde_json::json!({"secret_access_key": "abc123", "empty": ""}).as_object().unwrap().clone();
        assert_eq!(scrub("denied for abc123 and abc123", &secrets), "denied for [redacted] and [redacted]");
        assert_eq!(scrub("nothing here", &secrets), "nothing here", "an empty secret must not match everywhere");
    }

    fn plugin_with_entry(entry: &str) -> PluginInfo {
        PluginInfo {
            manifest: Manifest {
                id: "script".into(),
                name: "Script".into(),
                version: "0.1.0".into(),
                protocol: 1,
                entry: vec![entry.into(), "plugin.py".into()],
                description: String::new(),
                permissions: Default::default(),
            },
            dir: PathBuf::from("no-such-plugin-dir"),
            builtin: false,
        }
    }

    #[test]
    fn a_bare_entry_missing_from_the_plugin_folder_runs_from_path() {
        // cargo is on PATH wherever these tests run.
        let exe = plugin_with_entry("cargo").executable();
        assert!(exe.is_file(), "{}", exe.display());
        assert!(!exe.starts_with("no-such-plugin-dir"));
    }

    #[test]
    fn an_entry_with_a_folder_stays_inside_the_plugin_folder() {
        let exe = plugin_with_entry("bin/cargo").executable();
        assert!(exe.starts_with("no-such-plugin-dir"), "{}", exe.display());
    }

    #[test]
    fn unique_temp_names_never_collide() {
        let a = unique_temp_name(".install", "");
        let b = unique_temp_name(".install", "");
        assert_ne!(a, b);
    }

    #[test]
    fn non_string_secrets_and_preview_records_are_scrubbed() {
        let secrets = serde_json::json!({
            "pin": 987654,
            "nested": {"token": "tok_secret_99", "codes": [424242, "alpha_secret"]},
            "flag": true,
            "empty": "",
            "none": null,
        })
        .as_object()
        .unwrap()
        .clone();
        assert_eq!(
            scrub("pin=987654 tok=tok_secret_99 code=424242 alpha_secret true null", &secrets),
            "pin=[redacted] tok=[redacted] code=[redacted] [redacted] true null"
        );
        let node = NodeRecord {
            id: "node:tok_secret_99".into(),
            label: "SecretLabel".into(),
            properties: serde_json::json!({
                "pin": 987654,
                "note": "contains alpha_secret",
                "count": 7,
                "nested": ["tok_secret_99", 424242],
            })
            .as_object()
            .unwrap()
            .clone(),
        };
        let scrubbed_node = scrub_node(node, &secrets);
        assert_eq!(scrubbed_node.id, "node:[redacted]");
        assert_eq!(scrubbed_node.properties["pin"], "[redacted]");
        assert_eq!(scrubbed_node.properties["note"], "contains [redacted]");
        assert_eq!(scrubbed_node.properties["count"], 7);
        assert_eq!(scrubbed_node.properties["nested"], serde_json::json!(["[redacted]", "[redacted]"]));

        let edge = EdgeRecord {
            id: "e:424242".into(),
            source: "tok_secret_99".into(),
            target: "safe".into(),
            rel_type: "USES".into(),
            properties: serde_json::json!({"raw": "pin 987654"}).as_object().unwrap().clone(),
        };
        let scrubbed_edge = scrub_edge(edge, &secrets);
        assert_eq!(scrubbed_edge.id, "e:[redacted]");
        assert_eq!(scrubbed_edge.source, "[redacted]");
        assert_eq!(scrubbed_edge.properties["raw"], "pin [redacted]");
    }

    #[test]
    fn install_validates_script_entry_and_uninstall_cleans_approval() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let prev_cfg = std::env::var_os("KHONSU_CONFIG_DIR");
        std::env::set_var("KHONSU_CONFIG_DIR", dir.path().join("config"));

        // Missing script when entry[0] is on PATH is refused.
        let bad_src = dir.path().join("bad-plugin");
        fs::create_dir_all(&bad_src).unwrap();
        fs::write(
            bad_src.join(MANIFEST_FILE),
            r#"{"id":"scripted","name":"Scripted","version":"0.1.0","protocol":1,"entry":["cargo","missing.py"]}"#,
        )
        .unwrap();
        let err = install(&bad_src).unwrap_err();
        assert!(err.to_string().contains("missing.py"), "{err}");

        // Valid script installs, approves, and uninstall removes approval record too.
        let good_src = dir.path().join("good-plugin");
        fs::create_dir_all(&good_src).unwrap();
        fs::write(
            good_src.join(MANIFEST_FILE),
            r#"{"id":"scripted","name":"Scripted","version":"0.1.0","protocol":1,"entry":["cargo","plugin.py"]}"#,
        )
        .unwrap();
        fs::write(good_src.join("plugin.py"), "print()").unwrap();
        let installed = install(&good_src).unwrap();
        approve(&installed).unwrap();
        assert!(settings::load_approvals().iter().any(|a| a.plugin == "scripted"));

        // Reinstall with broken script fails and leaves the installed version intact.
        assert!(install(&bad_src).is_err());
        assert_eq!(find("scripted").unwrap().manifest.version, "0.1.0");
        assert!(find("scripted").unwrap().dir.join("plugin.py").is_file());

        uninstall("scripted").unwrap();
        assert!(!settings::load_approvals().iter().any(|a| a.plugin == "scripted"));

        match prev_cfg {
            Some(v) => std::env::set_var("KHONSU_CONFIG_DIR", v),
            None => std::env::remove_var("KHONSU_CONFIG_DIR"),
        }
    }

    #[test]
    fn nonzero_exit_fails_describe_sync_analyze_and_test_timeout_scrubs_secrets() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let prev_cfg = std::env::var_os("KHONSU_CONFIG_DIR");
        std::env::set_var("KHONSU_CONFIG_DIR", dir.path().join("config"));

        let plugin_dir = dir.path().join("crash-plugin");
        fs::create_dir_all(&plugin_dir).unwrap();

        #[cfg(windows)]
        let (script_name, script_body) = (
            "run.cmd",
            concat!(
                "@echo off\r\n",
                "if \"%1\"==\"describe\" (\r\n",
                "  echo {\"type\":\"describe\",\"name\":\"Crash\",\"version\":\"0.1.0\"}\r\n",
                "  echo stderr-from-describe 1>&2\r\n",
                "  exit /b 7\r\n",
                ")\r\n",
                "if \"%1\"==\"sync\" (\r\n",
                "  echo {\"type\":\"done\",\"nodes\":0,\"edges\":0}\r\n",
                "  echo stderr-from-sync 1>&2\r\n",
                "  exit /b 9\r\n",
                ")\r\n",
                "if \"%1\"==\"analyze\" (\r\n",
                "  echo {\"type\":\"analysis_done\",\"subjects\":0}\r\n",
                "  echo stderr-from-analyze 1>&2\r\n",
                "  exit /b 11\r\n",
                ")\r\n",
                "if \"%1\"==\"test\" (\r\n",
                "  echo leaked super_secret_tok 1>&2\r\n",
                "  ping -n 5 127.0.0.1 >nul\r\n",
                "  exit /b 0\r\n",
                ")\r\n",
            ),
        );
        #[cfg(not(windows))]
        let (script_name, script_body) = (
            "run.sh",
            concat!(
                "#!/bin/sh\n",
                "case \"$1\" in\n",
                "  describe) echo '{\"type\":\"describe\",\"name\":\"Crash\",\"version\":\"0.1.0\"}'; echo stderr-from-describe >&2; exit 7 ;;\n",
                "  sync) echo '{\"type\":\"done\",\"nodes\":0,\"edges\":0}'; echo stderr-from-sync >&2; exit 9 ;;\n",
                "  analyze) echo '{\"type\":\"analysis_done\",\"subjects\":0}'; echo stderr-from-analyze >&2; exit 11 ;;\n",
                "  test) echo 'leaked super_secret_tok' >&2; sleep 5; exit 0 ;;\n",
                "esac\n",
            ),
        );

        let script_path = plugin_dir.join(script_name);
        fs::write(&script_path, script_body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let info = PluginInfo {
            manifest: Manifest {
                id: "crash".into(),
                name: "Crash".into(),
                version: "0.1.0".into(),
                protocol: PROTOCOL_VERSION,
                entry: vec![script_name.into()],
                description: String::new(),
                permissions: Permissions::default(),
            },
            dir: plugin_dir.clone(),
            builtin: true,
        };

        let desc_err = describe_within(&info, std::time::Duration::from_secs(5)).unwrap_err().to_string();
        assert!(desc_err.contains("describe exited"), "{desc_err}");
        assert!(desc_err.contains("stderr-from-describe"), "{desc_err}");

        let cancel = AtomicBool::new(false);
        let req = Request {
            protocol: PROTOCOL_VERSION,
            secrets: serde_json::json!({"api_key": "super_secret_tok"}).as_object().unwrap().clone(),
            ..Request::default()
        };
        let sync_err = run_sync(&info, &req, &cancel, |_| {}, |_| Ok(())).unwrap_err().to_string();
        assert!(sync_err.contains("after reporting done"), "{sync_err}");
        assert!(sync_err.contains("stderr-from-sync"), "{sync_err}");

        let analyze_req = khonsu_plugin_protocol::AnalyzeRequest {
            protocol: PROTOCOL_VERSION,
            analysis: "demo".into(),
            ..Default::default()
        };
        let analyze_err = run_analyze(&info, &analyze_req, &cancel, std::time::Duration::from_secs(5), |_| {})
            .unwrap_err()
            .to_string();
        assert!(analyze_err.contains("after finishing the analysis"), "{analyze_err}");
        assert!(analyze_err.contains("stderr-from-analyze"), "{analyze_err}");

        let test_err = test_within(&info, &req, std::time::Duration::from_millis(300)).unwrap_err().to_string();
        assert!(test_err.contains("test took more than"), "{test_err}");
        assert!(!test_err.contains("super_secret_tok"), "secret leaked on timeout: {test_err}");

        match prev_cfg {
            Some(v) => std::env::set_var("KHONSU_CONFIG_DIR", v),
            None => std::env::remove_var("KHONSU_CONFIG_DIR"),
        }
    }

    #[test]
    fn sync_source_preserves_concurrent_edits_and_preview_scrubs_samples() {
        let _guard = CONFIG_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let prev_cfg = std::env::var_os("KHONSU_CONFIG_DIR");
        let cfg = dir.path().join("config");
        std::env::set_var("KHONSU_CONFIG_DIR", &cfg);

        let plugin_src = dir.path().join("emit-plugin");
        fs::create_dir_all(&plugin_src).unwrap();
        #[cfg(windows)]
        let (script_name, script_body) = (
            "emit.cmd",
            concat!(
                "@echo off\r\n",
                "if \"%1\"==\"describe\" (\r\n",
                "  echo {\"type\":\"describe\",\"name\":\"Emit\",\"version\":\"0.1.0\"}\r\n",
                "  exit /b 0\r\n",
                ")\r\n",
                "if \"%1\"==\"sync\" (\r\n",
                "  echo {\"type\":\"node\",\"id\":\"n-tok99\",\"label\":\"Item\",\"properties\":{\"note\":\"has tok99\"}}\r\n",
                "  echo {\"type\":\"edge\",\"id\":\"e-tok99\",\"source\":\"n-tok99\",\"target\":\"n-tok99\",\"rel_type\":\"SELF\",\"properties\":{\"raw\":\"tok99\"}}\r\n",
                "  echo {\"type\":\"done\",\"nodes\":1,\"edges\":1}\r\n",
                "  exit /b 0\r\n",
                ")\r\n",
            ),
        );
        #[cfg(not(windows))]
        let (script_name, script_body) = (
            "emit.sh",
            concat!(
                "#!/bin/sh\n",
                "case \"$1\" in\n",
                "  describe) echo '{\"type\":\"describe\",\"name\":\"Emit\",\"version\":\"0.1.0\"}' ;;\n",
                "  sync)\n",
                "    echo '{\"type\":\"node\",\"id\":\"n-tok99\",\"label\":\"Item\",\"properties\":{\"note\":\"has tok99\"}}'\n",
                "    echo '{\"type\":\"edge\",\"id\":\"e-tok99\",\"source\":\"n-tok99\",\"target\":\"n-tok99\",\"rel_type\":\"SELF\",\"properties\":{\"raw\":\"tok99\"}}'\n",
                "    echo '{\"type\":\"done\",\"nodes\":1,\"edges\":1}'\n",
                "    ;;\n",
                "esac\n",
            ),
        );
        fs::write(
            plugin_src.join(MANIFEST_FILE),
            format!(r#"{{"id":"emit","name":"Emit","version":"0.1.0","protocol":1,"entry":["{script_name}"]}}"#),
        )
        .unwrap();
        let script_path = plugin_src.join(script_name);
        fs::write(&script_path, script_body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let installed = install(&plugin_src).unwrap();
        approve(&installed).unwrap();

        let cancel = AtomicBool::new(false);
        let req = Request {
            protocol: PROTOCOL_VERSION,
            secrets: serde_json::json!({"api_key": "tok99"}).as_object().unwrap().clone(),
            ..Request::default()
        };
        let prev = preview(&installed, &req, &cancel, |_| {}).unwrap();
        assert_eq!(prev.sample_nodes[0].id, "n-[redacted]");
        assert_eq!(prev.sample_nodes[0].properties["note"], "has [redacted]");
        assert_eq!(prev.sample_edges[0].id, "e-[redacted]");
        assert_eq!(prev.sample_edges[0].properties["raw"], "[redacted]");

        // Sync merges only sync state fields without clobbering concurrent user edits.
        let db = dir.path().join("graph");
        let mut graph = Graph::create(&db, "test").unwrap();
        let initial = Source {
            id: "s-emit".into(),
            name: "Original Name".into(),
            plugin: "emit".into(),
            graph: db.clone(),
            config: serde_json::json!({"k": "old"}).as_object().unwrap().clone(),
            secret_keys: Vec::new(),
            cursor: None,
            patterns: Vec::new(),
            last_sync: None,
            runs: Vec::new(),
        };
        settings::upsert_source(initial.clone()).unwrap();
        // Simulate a concurrent user edit to name/config before sync finishes.
        let mut edited = initial.clone();
        edited.name = "Renamed By User".into();
        edited.config.insert("k".into(), serde_json::json!("new"));
        settings::upsert_source(edited).unwrap();

        sync_source(&mut graph, &initial, SyncMode::Full, &cancel, |_| {}).unwrap();
        let saved = settings::load_sources().into_iter().find(|s| s.id == "s-emit").unwrap();
        assert_eq!(saved.name, "Renamed By User");
        assert_eq!(saved.config["k"], "new");
        assert!(saved.last_sync.as_ref().unwrap().ok);
        assert_eq!(saved.runs.len(), 1);

        match prev_cfg {
            Some(v) => std::env::set_var("KHONSU_CONFIG_DIR", v),
            None => std::env::remove_var("KHONSU_CONFIG_DIR"),
        }
    }
}
