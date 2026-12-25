//! Shared fixtures for the storage initialization tests.

#![allow(unsafe_code)]

#[cfg(any(feature = "redb", feature = "turso"))]
use tempfile::tempdir;

pub(super) struct LocalDatabaseUrlGuard {
    original: Option<String>,
}

impl LocalDatabaseUrlGuard {
    pub(super) fn set_invalid() -> Self {
        let original = std::env::var("LOCAL_DATABASE_URL").ok();
        unsafe {
            std::env::set_var("LOCAL_DATABASE_URL", "invalid://redb-only-test");
        }
        Self { original }
    }
}

impl Drop for LocalDatabaseUrlGuard {
    fn drop(&mut self) {
        unsafe {
            if let Some(value) = &self.original {
                std::env::set_var("LOCAL_DATABASE_URL", value);
            } else {
                std::env::remove_var("LOCAL_DATABASE_URL");
            }
        }
    }
}

/// Isolated temporary root: `std::env::temp_dir` (and therefore `tempfile`)
/// resolves inside it while the guard lives.
#[cfg(any(feature = "redb", feature = "turso"))]
pub(super) struct TempRootGuard {
    root: tempfile::TempDir,
    original: Option<std::ffi::OsString>,
}

#[cfg(any(feature = "redb", feature = "turso"))]
impl TempRootGuard {
    pub(super) fn new() -> Self {
        let root = tempdir().expect("failed to create the isolated temp root");
        let original = std::env::var_os("TMPDIR");
        unsafe {
            std::env::set_var("TMPDIR", root.path());
        }
        Self { root, original }
    }

    pub(super) fn path(&self) -> &std::path::Path {
        self.root.path()
    }
}

#[cfg(any(feature = "redb", feature = "turso"))]
impl Drop for TempRootGuard {
    fn drop(&mut self) {
        unsafe {
            if let Some(value) = &self.original {
                std::env::set_var("TMPDIR", value);
            } else {
                std::env::remove_var("TMPDIR");
            }
        }
    }
}

/// Every `cache.redb` file below `root`, found through `std::fs::read_dir` so
/// the assertion never trusts the guard it checks.
#[cfg(all(feature = "turso", feature = "redb"))]
pub(super) fn cache_files_under(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name == "cache.redb") {
                found.push(path);
            }
        }
    }
    found
}
