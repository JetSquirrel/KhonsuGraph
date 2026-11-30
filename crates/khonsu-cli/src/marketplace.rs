//! `khonsu plugin marketplace` and the `khonsu plugin` commands that go through one:
//! search, install by name, update, pack and publish. See
//! `khonsu_core::marketplace` and `docs/marketplace.md`.

use std::path::PathBuf;

use clap::{Args, Subcommand};
use khonsu_core::marketplace::{self, MarketError, Update};
use khonsu_core::plugin;
use serde_json::{json, Value};

use crate::{approval, CliError, NOT_ENFORCED};

#[derive(Subcommand)]
pub enum MarketplaceCommand {
    /// The marketplaces `khonsu plugin search` and `install` look in.
    List,
    /// Add a marketplace: an https address, owner/repo on GitHub, or a folder holding marketplace.json.
    Add {
        location: String,
        /// The name to know it by; otherwise the one its index gives.
        #[arg(long)]
        name: Option<String>,
        /// Replace an existing marketplace that already uses the same name.
        #[arg(long)]
        force: bool,
    },
    /// Forget a marketplace. Plugins installed from it stay.
    Remove { name: String },
    /// Bring the official marketplace back after removing or replacing it.
    Restore,
}

#[derive(Args)]
pub struct PackArgs {
    /// The plugin folder, holding khonsu-plugin.json.
    dir: PathBuf,
    /// Where the archive goes.
    #[arg(long, short = 'o', default_value = ".")]
    out: PathBuf,
    /// The platform it runs on, such as macos-aarch64 or windows-x86_64, or
    /// `any`. Defaults to this machine's when the entry is a file in the
    /// package, and to `any` when it is a program found on PATH.
    #[arg(long)]
    target: Option<String>,
    /// A file to add at the top of the package: the executable a build left
    /// elsewhere, such as target/release/khonsu-plugin-x. Repeat for several.
    #[arg(long = "bin")]
    extra: Vec<PathBuf>,
}

#[derive(Args)]
pub struct PublishArgs {
    /// The plugin folder, holding khonsu-plugin.json.
    dir: PathBuf,
    /// The marketplace folder: its marketplace.json is updated, or made.
    #[arg(long)]
    to: PathBuf,
    /// As for `khonsu plugin pack`.
    #[arg(long)]
    target: Option<String>,
    /// As for `khonsu plugin pack`.
    #[arg(long = "bin")]
    extra: Vec<PathBuf>,
    /// List the package at <BASE_URL>/<file> instead of beside the index, for
    /// packages hosted somewhere else, such as a release's assets.
    #[arg(long)]
    base_url: Option<String>,
}

impl From<MarketError> for CliError {
    fn from(err: MarketError) -> Self {
        let kind = match &err {
            MarketError::Plugin(_) => "plugin",
            MarketError::Io(_) => "io",
            MarketError::UnknownMarketplace(_) | MarketError::NoSuchPlugin(_) => "not_found",
            MarketError::Hash { .. } => "hash_mismatch",
            MarketError::Fetch { .. } | MarketError::BadIndex { .. } => "marketplace",
            MarketError::Ambiguous { .. } | MarketError::Location(_) => "usage",
            MarketError::NoPackage { .. } => "no_package",
            MarketError::Pack(_) => "pack",
        };
        CliError::new(kind, err.to_string())
    }
}

pub fn run(command: MarketplaceCommand) -> Result<Value, CliError> {
    match command {
        MarketplaceCommand::List => Ok(json!({ "marketplaces": marketplace::list() })),
        MarketplaceCommand::Add { location, name, force } => {
            let (added, index) = marketplace::add_with_options(&location, name.as_deref(), force)?;
            let plugins: Vec<Value> = index.plugins.iter().map(|e| json!({ "id": e.id, "version": e.version })).collect();
            Ok(json!({ "added": added, "plugins": plugins }))
        }
        MarketplaceCommand::Remove { name } => {
            marketplace::remove(&name)?;
            Ok(json!({ "removed": name }))
        }
        MarketplaceCommand::Restore => {
            marketplace::restore_official()?;
            Ok(json!({ "marketplaces": marketplace::list() }))
        }
    }
}

pub fn search(query: Option<&str>, only: Option<&str>) -> Result<Value, CliError> {
    let (plugins, unreachable) = marketplace::available(query, only)?;
    let mut out = json!({ "plugins": plugins });
    if !unreachable.is_empty() {
        out["unreachable"] = json!(unreachable);
    }
    Ok(out)
}

/// What to say after an install or update, approved or not.
pub(crate) fn approval_note(id: &str, approved: bool) -> String {
    if approved {
        NOT_ENFORCED.to_string()
    } else if approval::approving_agent().is_some() {
        format!("Ask the person to approve {id} in the KhonsuGraph window before syncing; an agent may not. {NOT_ENFORCED}")
    } else {
        format!("Run `khonsu plugin approve {id}` before syncing. {NOT_ENFORCED}")
    }
}

fn installed_json(installed: &marketplace::Installed, approved: bool) -> Value {
    let manifest = &installed.plugin.manifest;
    json!({
        "installed": manifest.id,
        "version": manifest.version,
        "replaced": installed.replaced,
        "marketplace": installed.marketplace,
        "target": installed.target,
        "sha256": installed.sha256,
        "dir": installed.plugin.dir,
        "permissions": manifest.permissions,
        "approved": approved,
        "sandboxed": false,
        "note": approval_note(&manifest.id, approved),
    })
}

pub fn install(spec: &str, yes: bool) -> Result<Value, CliError> {
    let looks_like_path = spec.contains(['/', '\\']) || spec.ends_with(".zip");
    if looks_like_path {
        return Err(CliError::usage(format!("{spec}: no such directory or archive")));
    }
    // Asked before anything is installed, and answered after: the install
    // itself is the person's to keep or not, the approval is not the agent's.
    let agent = approval::approving_agent().filter(|_| yes);
    let installed = marketplace::install(spec)?;
    let approve = yes && agent.is_none();
    if approve {
        plugin::approve(&installed.plugin)?;
    }
    let out = installed_json(&installed, approve);
    match agent {
        Some(agent) => Err(approval::refusal(&agent, &[&installed.plugin.manifest.id], out)),
        None => Ok(out),
    }
}

pub fn update(only: Option<&str>, dry_run: bool, yes: bool) -> Result<Value, CliError> {
    if let Some(agent) = approval::approving_agent().filter(|_| yes && !dry_run) {
        // Check what would change first so an agent running `update --yes` does
        // not overwrite an already-approved working plugin with an unapproved one.
        let planned = marketplace::update(only, true)?;
        let mut out = Vec::new();
        let mut would_update = Vec::new();
        for result in &planned {
            out.push(match result {
                Update::Updated { installed } => {
                    would_update.push(installed.plugin.manifest.id.as_str());
                    json!({
                        "status": "would_update",
                        "plugin": installed.plugin.manifest.id,
                        "from": installed.replaced,
                        "to": installed.plugin.manifest.version,
                        "marketplace": installed.marketplace,
                        "permissions": installed.plugin.manifest.permissions,
                    })
                }
                other => serde_json::to_value(other).expect("update serializes"),
            });
        }
        if !would_update.is_empty() {
            let detail = json!({ "dry_run": false, "applied": false, "plugins": out });
            return Err(approval::refusal(&agent, &would_update, detail));
        }
        return Ok(json!({ "dry_run": false, "plugins": out }));
    }
    let results = marketplace::update(only, dry_run)?;
    let mut out = Vec::new();
    for result in &results {
        out.push(match result {
            Update::Updated { installed } if dry_run => json!({
                "status": "would_update",
                "plugin": installed.plugin.manifest.id,
                "from": installed.replaced,
                "to": installed.plugin.manifest.version,
                "marketplace": installed.marketplace,
                "permissions": installed.plugin.manifest.permissions,
            }),
            Update::Updated { installed } => {
                if yes {
                    plugin::approve(&installed.plugin)?;
                }
                let mut value = installed_json(installed, yes);
                value["status"] = json!("updated");
                value
            }
            other => serde_json::to_value(other).expect("update serializes"),
        });
    }
    Ok(json!({ "dry_run": dry_run, "plugins": out }))
}

pub fn pack(args: PackArgs) -> Result<Value, CliError> {
    let packed = marketplace::pack(&args.dir, &args.out, args.target.as_deref(), &args.extra)?;
    Ok(serde_json::to_value(packed).expect("packed serializes"))
}

pub fn publish(args: PublishArgs) -> Result<Value, CliError> {
    let published = marketplace::publish(&args.dir, &args.to, args.target.as_deref(), &args.extra, args.base_url.as_deref())?;
    let mut out = serde_json::to_value(&published).expect("published serializes");
    out["next"] = json!(format!(
        "Share the folder {} (commit and push it, or upload it); others run `khonsu plugin marketplace add <its address>` once, then `khonsu plugin install {}`.",
        args.to.display(),
        published.packed.id
    ));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!("khonsu-cli-mkt-{}-{nanos}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_plugin(dir: &Path, version: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("khonsu-plugin.json"),
            format!(
                r#"{{"id": "shelf", "name": "Shelf", "version": "{version}", "protocol": 1, "entry": ["cargo", "plugin.py"], "permissions": {{"read_files": true}}}}"#
            ),
        )
        .unwrap();
        fs::write(dir.join("plugin.py"), format!("print({version:?})")).unwrap();
    }

    #[test]
    fn agent_update_yes_refuses_without_replacing_approved_plugin() {
        let dir = TempDir::new();
        let root = dir.path();
        let prev_cfg = std::env::var_os("KHONSU_CONFIG_DIR");
        let prev_agent = std::env::var_os("KHONSU_AGENT");
        std::env::set_var("KHONSU_CONFIG_DIR", root.join("config"));
        std::env::remove_var("KHONSU_AGENT");

        marketplace::remove(marketplace::OFFICIAL).unwrap();
        let src = root.join("shelf");
        let market = root.join("market");
        write_plugin(&src, "0.1.0");
        marketplace::publish(&src, &market, None, &[], None).unwrap();
        marketplace::add(market.to_str().unwrap(), None).unwrap();

        let installed = marketplace::install("shelf").unwrap();
        plugin::approve(&installed.plugin).unwrap();
        assert_eq!(plugin::approval_state(&installed.plugin), plugin::ApprovalState::Approved);

        // Publish a newer version.
        write_plugin(&src, "0.2.0");
        marketplace::publish(&src, &market, None, &[], None).unwrap();

        // An agent running `update --yes` must be refused with exit 4 WITHOUT
        // overwriting the already-approved 0.1.0 plugin on disk.
        std::env::set_var("KHONSU_AGENT", "Tester");
        let err = update(Some("shelf"), false, true).unwrap_err();
        assert_eq!(err.code, approval::NEEDS_CONFIRMATION);
        assert_eq!(err.kind, "needs_confirmation");

        let current = plugin::find("shelf").unwrap();
        assert_eq!(current.manifest.version, "0.1.0");
        assert_eq!(plugin::approval_state(&current), plugin::ApprovalState::Approved);

        match prev_cfg {
            Some(v) => std::env::set_var("KHONSU_CONFIG_DIR", v),
            None => std::env::remove_var("KHONSU_CONFIG_DIR"),
        }
        match prev_agent {
            Some(v) => std::env::set_var("KHONSU_AGENT", v),
            None => std::env::remove_var("KHONSU_AGENT"),
        }
    }
}
