//! `workspace.*` methods (see `lib.rs`): what the tabs ask of the file system. All of them are quick and
//! leave the graph alone, so the window may call them with `callSync`.

use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

use crate::{arg, unknown, Reply};

/// The extension of a page spec.
const SPEC_EXTENSION: &str = "page";

pub fn call(method: &str, args: &Json) -> Reply {
    match method {
        // {path} → {path, isFile, isSpec, title}: the path made absolute, whether a file is there, whether
        // it is a `.page` file, and what its tab is called.
        "workspace.page" => {
            let path: PathBuf = arg(args, "path")?;
            let path = std::path::absolute(&path).unwrap_or(path);
            Ok(json!({
                "path": path,
                "isFile": path.is_file(),
                "isSpec": is_spec(&path),
                "title": title_for(&path),
            }))
        }
        // {a, b} → whether the two paths name one file.
        "workspace.sameFile" => Ok(json!(same_file(&arg::<PathBuf>(args, "a")?, &arg::<PathBuf>(args, "b")?))),
        // → the directory a save dialog for an export starts in.
        "workspace.exportDir" => Ok(json!(dirs::download_dir().unwrap_or_else(std::env::temp_dir))),
        _ => unknown(method),
    }
}

/// Whether `path` is a page spec: a file with the `.page` extension.
fn is_spec(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(SPEC_EXTENSION))
}

/// The default title of a page tab: the file's stem.
fn title_for(path: &Path) -> String {
    path.file_stem()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// Two paths name one file, however they were written.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_tab_is_named_for_its_file() {
        assert_eq!(title_for(Path::new("/work/exposure.page")), "exposure");
        assert_eq!(title_for(Path::new("exposure.v2.page")), "exposure.v2");
    }

    #[test]
    fn one_file_written_two_ways_is_the_same_file() {
        let dir = std::env::temp_dir().join(format!("khonsu-same-file-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("a.page");
        std::fs::write(&file, "").unwrap();
        assert!(same_file(&file, &dir.join("sub").join("..").join("a.page")));
        assert!(is_spec(&file));
        assert!(!is_spec(&dir.join("sub")));
        // Neither exists: only the same words are the same file.
        assert!(same_file(&dir.join("gone.page"), &dir.join("gone.page")));
        assert!(!same_file(&dir.join("gone.page"), &dir.join("other.page")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
