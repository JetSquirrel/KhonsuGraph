use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&manifest_dir);

    let lock_path = workspace_root.join("Cargo.lock");
    let toml_path = workspace_root.join("Cargo.toml");

    println!("cargo:rerun-if-changed={}", lock_path.display());
    println!("cargo:rerun-if-changed={}", toml_path.display());

    let version = extract_from_lock(&lock_path)
        .or_else(|| extract_from_workspace_toml(&toml_path))
        .expect("could not determine hawdb version from Cargo.lock or workspace Cargo.toml");

    println!("cargo:rustc-env=KHONSU_HAWDB_VERSION={version}");
}

fn extract_from_lock(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_hawdb = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line == "[[package]]" {
            in_hawdb = false;
            continue;
        }
        if line == r#"name = "hawdb""# {
            in_hawdb = true;
            continue;
        }
        if in_hawdb {
            if let Some(rest) = line.strip_prefix("version = ") {
                let version = rest.trim().trim_matches('"');
                if !version.is_empty() {
                    return Some(version.to_string());
                }
            }
        }
    }
    None
}

fn extract_from_workspace_toml(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_deps = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_deps = line == "[workspace.dependencies]";
            continue;
        }
        if !in_deps || !line.starts_with("hawdb") {
            continue;
        }
        let Some(after_eq) = line.split_once('=').map(|(_, rhs)| rhs.trim()) else {
            continue;
        };
        // Handle `hawdb = "=0.39.0"` or `hawdb = { version = "=0.39.0", ... }`
        let value = if let Some(idx) = after_eq.find("version") {
            after_eq[idx..].split_once('=').map(|(_, rhs)| rhs.trim())?
        } else {
            after_eq
        };
        let quoted = value.split('"').nth(1)?;
        let version = quoted.trim_start_matches(|c: char| !c.is_ascii_digit());
        if !version.is_empty() {
            return Some(version.to_string());
        }
    }
    None
}
