//! Config template generation (`config show-template` / `config init`).

use anyhow::Context;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use crate::config::Config;

/// Build the starter configuration TOML string.
///
/// Sets `storage_mode = "local"` so the default redb path is used without a
/// remote Turso account. Documented in `docs/CONFIGURATION_GUIDE.md`.
pub fn render_config_template() -> anyhow::Result<String> {
    let mut config = Config::default();
    config.database.storage_mode = Some("local".to_string());
    toml::to_string_pretty(&config).context("Failed to serialize config template")
}

/// Print a starter configuration template (TOML) to stdout.
pub async fn show_config_template() -> anyhow::Result<()> {
    let toml = render_config_template()?;
    println!("{toml}");
    Ok(())
}

/// Write a starter configuration to `path` (default `do-memory-cli.toml`).
///
/// Refuses to overwrite an existing file. The written config uses
/// `storage_mode = "local"` by default so it is immediately usable with redb.
pub async fn init_config(path: &Path) -> anyhow::Result<()> {
    write_config_template(path)
}

/// Synchronous write helper (unit-tested).
pub fn write_config_template(path: &Path) -> anyhow::Result<()> {
    let toml = render_config_template()?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory {}", parent.display()))?;
    }

    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => anyhow::bail!(
            "Config file already exists at {}; refusing to overwrite.",
            path.display()
        ),
        Err(err) => {
            return Err(err)
                .with_context(|| format!("Failed to create config at {}", path.display()));
        }
    };
    file.write_all(toml.as_bytes())
        .with_context(|| format!("Failed to write config to {}", path.display()))?;
    println!("✓ Wrote starter configuration to {}", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn render_template_is_valid_toml_with_local_mode() {
        let toml = render_config_template().expect("render");
        assert!(
            toml.contains("storage_mode"),
            "template should set storage_mode"
        );
        let parsed: Config = toml::from_str(&toml).expect("template must parse as Config");
        assert_eq!(parsed.database.storage_mode.as_deref(), Some("local"));
        assert!(parsed.storage.max_episodes_cache > 0);
        assert_ne!(parsed.cli.default_format.len(), 0);
    }

    #[test]
    fn write_config_template_creates_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("do-memory-cli.toml");
        write_config_template(&path).expect("write");
        assert!(path.exists());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("storage_mode"));
    }

    #[test]
    fn write_config_template_refuses_overwrite() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("existing.toml");
        std::fs::write(&path, "already here").unwrap();
        let err = write_config_template(&path).expect_err("must refuse overwrite");
        assert!(
            err.to_string().contains("refusing to overwrite"),
            "got: {err}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "already here");
    }

    #[test]
    fn concurrent_writers_create_exactly_one_local_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let barrier = std::sync::Barrier::new(2);
        let write = || {
            barrier.wait();
            write_config_template(&path)
        };

        let results = std::thread::scope(|scope| {
            let other = scope.spawn(write);
            [write(), other.join().unwrap()]
        });

        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let err = results.into_iter().find_map(Result::err).unwrap();
        assert!(err.to_string().contains("refusing to overwrite"), "{err}");
        let content = std::fs::read_to_string(&path).unwrap();
        let parsed: Config = toml::from_str(&content).unwrap();
        assert_eq!(parsed.database.storage_mode.as_deref(), Some("local"));
    }

    #[cfg(unix)]
    #[test]
    fn write_config_template_refuses_dangling_symlink() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let target = dir.path().join("missing.toml");
        std::os::unix::fs::symlink(&target, &path).unwrap();

        let err = write_config_template(&path).expect_err("must refuse symlink");
        assert!(err.to_string().contains("refusing to overwrite"), "{err}");
        assert_eq!(std::fs::read_link(&path).unwrap(), target);
        assert!(!target.exists());
    }

    #[test]
    fn write_config_template_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("cfg.toml");
        write_config_template(&path).expect("write nested");
        assert!(path.exists());
    }
}
