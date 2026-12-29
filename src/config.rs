use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Deserialize, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub active_days: u32,
    pub expected_orgs: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            active_days: 90,
            expected_orgs: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("invalid {}", path.display()))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("can't read {}", path.display())),
        }
    }
}

pub struct Paths {
    pub home: PathBuf,
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub config: PathBuf,
}

impl Paths {
    pub fn new() -> Result<Self> {
        let home = std::env::home_dir().context("can't find your home directory")?;
        Ok(Self::under(home))
    }

    pub fn under(home: PathBuf) -> Self {
        Self {
            cache: home.join("Library/Caches/pinax"),
            logs: home.join("Library/Logs/pinax"),
            config: home.join(".config/pinax/config.toml"),
            home,
        }
    }

    pub fn agent(&self) -> PathBuf {
        self.home.join("Library/LaunchAgents/dev.pinax.sync.plist")
    }

    pub fn database(&self) -> PathBuf {
        self.cache.join("cache.db")
    }

    pub fn create_dirs(&self) -> Result<()> {
        for dir in [&self.cache, &self.logs] {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .with_context(|| format!("can't create {}", dir.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_with_defaults_and_rejects_typos() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(Config::load(&path).unwrap(), Config::default());

        fs::write(&path, r#"expected_orgs = ["acme"]"#).unwrap();
        let config = Config::load(&path).unwrap();
        assert_eq!((config.active_days, config.expected_orgs.len()), (90, 1));

        fs::write(&path, r#"expected_org = ["acme"]"#).unwrap();
        assert!(Config::load(&path).is_err());
    }
}
