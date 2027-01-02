use super::{Config, ConfigWizard, Result};
use anyhow::Context;
use dialoguer::{Input, Select};
use std::path::Path;

use crate::config::loader::detect_format;

impl ConfigWizard {
    /// Choose where to save configuration
    pub fn choose_save_path(&self) -> Result<String> {
        println!("\n💾 Save Configuration");
        println!("Choose where to save your configuration file:\n");

        let paths = vec![
            "⭐ memory-cli.toml (Current directory - Recommended)",
            "🔒 .memory-cli.toml (Hidden file in current directory)",
            "📁 data/memory-cli.toml (Data directory)",
            "⚙️  Custom path (Specify your own location)",
        ];

        let selection = Select::with_theme(&self.theme)
            .with_prompt("Save location")
            .items(&paths)
            .default(0)
            .interact()?;

        match selection {
            0 => Ok("memory-cli.toml".to_string()),
            1 => Ok(".memory-cli.toml".to_string()),
            2 => {
                // Ensure data directory exists
                if let Err(e) = std::fs::create_dir_all("data") {
                    println!("⚠️  Warning: Could not create data directory: {}", e);
                }
                Ok("data/memory-cli.toml".to_string())
            }
            3 => {
                println!("\n💡 Tip: Use absolute paths or paths relative to current directory");
                println!("   Examples:");
                println!("   • ./config/memory.toml");
                println!("   • /etc/memory-cli/config.toml");
                println!("   • ~/.config/memory-cli.toml");

                let custom_path: String = Input::with_theme(&self.theme)
                    .with_prompt("\n  Enter custom path")
                    .validate_with(|input: &String| -> Result<(), &str> {
                        if input.trim().is_empty() {
                            return Err("Path cannot be empty");
                        }
                        if input.contains("..") {
                            return Err("Path traversal (..) not recommended");
                        }
                        // Check for valid file extension
                        if !input.ends_with(".toml")
                            && !input.ends_with(".json")
                            && !input.ends_with(".yaml")
                        {
                            return Err("File should have .toml, .json, or .yaml extension");
                        }
                        Ok(())
                    })
                    .interact_text()?;
                Ok(custom_path)
            }
            _ => Ok("memory-cli.toml".to_string()),
        }
    }

    /// Save configuration to file
    pub fn save_configuration(&self, config: &Config, path: &str) -> Result<()> {
        println!("\n💾 Saving configuration...");

        let file_path = Path::new(path);
        let format = detect_format(file_path).with_context(|| format!(
            "Unsupported config file format for '{}'. Supported formats: .toml, .json, .yaml, .yml",
            path
        ))?;

        // Serialize configuration in the detected format
        let content = format.serialize_content(config).with_context(|| {
            format!(
                "Failed to serialize configuration to {} format",
                format.extension()
            )
        })?;

        // Ensure parent directory exists
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).context(format!(
                    "Failed to create directory '{}'. Check write permissions.",
                    parent.display()
                ))?;
                println!("✓ Created directory: {}", parent.display());
            }
        }

        // Write configuration file
        std::fs::write(path, &content).context(format!(
            "Failed to write configuration to '{}'. Check write permissions and disk space.",
            path
        ))?;

        println!("✅ Configuration successfully saved to: {}", path);
        println!("\n💡 Next steps:");
        println!("   • Test your configuration: memory-cli --config {}", path);
        println!("   • Edit manually if needed: {}", path);
        println!("   • Run the wizard again to update: memory-cli config wizard");

        Ok(())
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;
    use crate::config::loader::load_config_from_file;
    use crate::config::types::ConfigPreset;
    use tempfile::tempdir;

    /// Issue #1495: Round-trip nondefault values through save_configuration
    /// and the real loader in temporary TOML, JSON and YAML files.
    #[test]
    fn test_save_configuration_roundtrip_all_formats() {
        let wizard = ConfigWizard::new();
        let temp_dir = tempdir().expect("Failed to create temp dir");

        let mut config = ConfigPreset::Local.create_config();
        config.storage.max_episodes_cache = 4242;
        config.storage.cache_ttl_seconds = 9999;
        config.storage.pool_size = 42;
        config.cli.default_format = "yaml".to_string();
        config.cli.progress_bars = false;
        config.cli.batch_size = 77;
        config.database.redb_path = Some("./custom/nondefault.redb".to_string());

        let test_cases = [
            ("roundtrip.toml", "toml"),
            ("roundtrip.json", "json"),
            ("roundtrip.yaml", "yaml"),
        ];

        for (filename, format_name) in &test_cases {
            let path = temp_dir.path().join(filename);
            let path_str = path.to_str().expect("Failed to convert path to string");

            wizard
                .save_configuration(&config, path_str)
                .unwrap_or_else(|e| panic!("Failed to save as {}: {}", format_name, e));

            assert!(path.exists(), "File {} was not created", filename);

            let loaded = load_config_from_file(&path)
                .unwrap_or_else(|e| panic!("Failed to load {}: {}", format_name, e));

            assert_eq!(
                loaded.storage.max_episodes_cache, 4242,
                "{}: max_episodes_cache mismatch",
                format_name
            );
            assert_eq!(
                loaded.storage.cache_ttl_seconds, 9999,
                "{}: cache_ttl_seconds mismatch",
                format_name
            );
            assert_eq!(
                loaded.storage.pool_size, 42,
                "{}: pool_size mismatch",
                format_name
            );
            assert_eq!(
                loaded.cli.default_format, "yaml",
                "{}: default_format mismatch",
                format_name
            );
            assert!(
                !loaded.cli.progress_bars,
                "{}: progress_bars mismatch",
                format_name
            );
            assert_eq!(
                loaded.cli.batch_size, 77,
                "{}: batch_size mismatch",
                format_name
            );
            assert_eq!(
                loaded.database.redb_path.as_deref(),
                Some("./custom/nondefault.redb"),
                "{}: redb_path mismatch",
                format_name
            );
        }
    }

    /// Issue #1495: Assert format rejection leaves an existing sentinel untouched.
    #[test]
    fn test_save_configuration_rejects_unsupported_format_preserves_file() {
        let wizard = ConfigWizard::new();
        let temp_dir = tempdir().expect("Failed to create temp dir");

        let sentinel_path = temp_dir.path().join("sentinel.txt");
        let sentinel_content = "SENTINEL: do not overwrite";
        std::fs::write(&sentinel_path, sentinel_content).expect("Failed to write sentinel");

        let config = ConfigPreset::Local.create_config();
        let path_str = sentinel_path.to_str().expect("Failed to convert path");

        let result = wizard.save_configuration(&config, path_str);
        assert!(result.is_err(), "Expected error for unsupported format");

        let content_after =
            std::fs::read_to_string(&sentinel_path).expect("Failed to read sentinel");
        assert_eq!(
            content_after, sentinel_content,
            "Sentinel file was modified on format rejection"
        );
    }

    /// Issue #1495: Verify default TOML save path still works (backward compat).
    #[test]
    fn test_save_configuration_default_toml() {
        let wizard = ConfigWizard::new();
        let temp_dir = tempdir().expect("Failed to create temp dir");

        let config = ConfigPreset::Local.create_config();
        let path = temp_dir.path().join("nested/dir/config.toml");
        let path_str = path.to_str().expect("Failed to convert path");

        wizard
            .save_configuration(&config, path_str)
            .expect("Failed to save TOML config");

        assert!(path.exists());
        assert!(path.parent().unwrap().exists());

        let loaded = load_config_from_file(&path).expect("Failed to load TOML config");
        assert_eq!(
            loaded.storage.max_episodes_cache,
            config.storage.max_episodes_cache
        );
    }
}
