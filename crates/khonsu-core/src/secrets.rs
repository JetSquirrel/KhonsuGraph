//! Data-source secrets in the system keychain (macOS Keychain, Windows
//! Credential Manager, Secret Service on Linux). They are handed to a plugin
//! on stdin at run time and never written to settings files or logs.

use serde_json::{Map, Value as Json};

const SERVICE: &str = "KhonsuGraph";

/// Where a test keeps secrets instead of the keychain: a file of its own, named by
/// `KHONSU_TEST_SECRETS`. A test that used the real keychain would leave entries in it, and wait forever
/// on macOS, which asks the person before a rebuilt program may read what an earlier build stored.
/// Debug builds only: a released KhonsuGraph never writes a secret to a file.
#[cfg(debug_assertions)]
mod test_file {
    use serde_json::{Map, Value as Json};
    use std::path::{Path, PathBuf};

    pub fn path() -> Option<PathBuf> {
        std::env::var_os("KHONSU_TEST_SECRETS").map(PathBuf::from)
    }

    pub fn read(path: &Path) -> Result<Map<String, Json>, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn change(path: &Path, change: impl FnOnce(&mut Map<String, Json>)) -> Result<(), String> {
        let mut all = read(path)?;
        change(&mut all);
        std::fs::write(path, Json::Object(all).to_string()).map_err(|e| e.to_string())
    }
}

fn entry(source: &str, key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("source:{source}:{key}")).map_err(|e| e.to_string())
}

pub fn set(source: &str, key: &str, value: &str) -> Result<(), String> {
    #[cfg(debug_assertions)]
    if let Some(path) = test_file::path() {
        return test_file::change(&path, |all| {
            all.insert(format!("{source}:{key}"), value.into());
        });
    }
    entry(source, key)?.set_password(value).map_err(|e| e.to_string())
}

pub fn get(source: &str, key: &str) -> Result<Option<String>, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = test_file::path() {
        return Ok(test_file::read(&path)?.get(&format!("{source}:{key}")).and_then(Json::as_str).map(str::to_string));
    }
    match entry(source, key)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

pub fn delete(source: &str, key: &str) -> Result<(), String> {
    #[cfg(debug_assertions)]
    if let Some(path) = test_file::path() {
        return test_file::change(&path, |all| {
            all.remove(&format!("{source}:{key}"));
        });
    }
    match entry(source, key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Collects a source's secrets for one plugin run.
pub fn load_all(source: &str, keys: &[String]) -> Result<Map<String, Json>, String> {
    let mut secrets = Map::new();
    for key in keys {
        if let Some(value) = get(source, key)? {
            secrets.insert(key.clone(), Json::String(value));
        }
    }
    Ok(secrets)
}
