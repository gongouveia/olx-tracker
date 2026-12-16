//! `settings.toml`: personal, non-secret settings written by `olx-tracker set`, such as the
//! address the negotiation templates use. Secrets go to `credentials.toml` instead.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use toml::{Table, Value};

pub const SETTINGS_FILE: &str = "settings.toml";

const HEADER: &str =
    "# Written by `olx-tracker set`. Personal settings: keep this file out of git.\n";
const OLX_SECTION: &str = "olx";
const MY_ADDRESS: &str = "my_address";

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The store kept in the same folder as the config file
    pub fn beside(config_path: &Path) -> Self {
        let dir = config_path.parent().unwrap_or_else(|| Path::new(""));
        Self::new(dir.join(SETTINGS_FILE))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn my_address(&self) -> Result<Option<String>> {
        let table = self.read()?;
        Ok(table
            .get(OLX_SECTION)
            .and_then(|olx| olx.get(MY_ADDRESS))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// Stores the address, or removes it when `address` is `None`. Other settings are kept.
    pub fn set_my_address(&self, address: Option<&str>) -> Result<()> {
        let mut table = self.read()?;
        let olx = table
            .entry(OLX_SECTION)
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .with_context(|| {
                format!("[{OLX_SECTION}] in {} is not a table", self.path.display())
            })?;
        match address {
            Some(address) => {
                olx.insert(MY_ADDRESS.to_owned(), Value::String(address.to_owned()));
            }
            None => {
                olx.remove(MY_ADDRESS);
            }
        }
        let body = toml::to_string(&table).context("Failed to format the settings")?;
        std::fs::write(&self.path, format!("{HEADER}{body}"))
            .with_context(|| format!("Failed to write {}", self.path.display()))
    }

    fn read(&self) -> Result<Table> {
        if !self.path.exists() {
            return Ok(Table::new());
        }
        let content = std::fs::read_to_string(&self.path)
            .with_context(|| format!("Failed to read {}", self.path.display()))?;
        toml::from_str(&content)
            .with_context(|| format!("{} is not valid TOML", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::new(dir.path().join(SETTINGS_FILE));
        (dir, store)
    }

    #[test]
    fn test_missing_file_has_no_address() {
        let (_dir, store) = temp_store();
        assert_eq!(store.my_address().unwrap(), None);
    }

    #[test]
    fn test_set_then_read_round_trips() {
        let (_dir, store) = temp_store();

        store.set_my_address(Some("Lisboa, \"Alvalade\"")).unwrap();

        assert_eq!(store.my_address().unwrap().as_deref(), Some("Lisboa, \"Alvalade\""));
    }

    #[test]
    fn test_clearing_keeps_other_settings() {
        let (_dir, store) = temp_store();
        std::fs::write(
            store.path(),
            "[olx]\nmy_address = \"Porto\"\nother = 1\n[extra]\nx = true\n",
        )
        .unwrap();

        store.set_my_address(None).unwrap();

        let table: Table = toml::from_str(&std::fs::read_to_string(store.path()).unwrap()).unwrap();
        assert_eq!(store.my_address().unwrap(), None);
        assert_eq!(table["olx"]["other"].as_integer(), Some(1));
        assert_eq!(table["extra"]["x"].as_bool(), Some(true));
    }

    #[test]
    fn test_written_file_starts_with_header() {
        let (_dir, store) = temp_store();
        store.set_my_address(Some("Braga")).unwrap();
        assert!(std::fs::read_to_string(store.path()).unwrap().starts_with(HEADER));
    }

    #[test]
    fn test_invalid_file_is_an_error() {
        let (_dir, store) = temp_store();
        std::fs::write(store.path(), "not toml [").unwrap();
        let err = store.my_address().unwrap_err();
        assert!(err.to_string().contains("is not valid TOML"), "{err}");
    }

    #[test]
    fn test_olx_not_a_table_is_an_error() {
        let (_dir, store) = temp_store();
        std::fs::write(store.path(), "olx = 3\n").unwrap();
        let err = store.set_my_address(Some("Faro")).unwrap_err();
        assert!(err.to_string().contains("is not a table"), "{err}");
    }

    #[test]
    fn test_beside_uses_config_folder() {
        let store = SettingsStore::beside(Path::new("some/dir/config.toml"));
        assert_eq!(store.path(), Path::new("some/dir").join(SETTINGS_FILE));
    }
}
