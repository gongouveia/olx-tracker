//! `settings.toml`: personal, non-secret settings written by `olx-tracker set`, such as the
//! address the negotiation templates use. Secrets go to `credentials.toml` instead.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use toml::{Table, Value};

pub const SETTINGS_FILE: &str = "settings.toml";

const HEADER: &str =
    "# Written by `olx-tracker set`. Personal settings: keep this file out of git.\n";
const OLX_SECTION: &str = "olx";
const MY_ADDRESS: &str = "my_address";
const LLM_SECTION: &str = "llm";
const LLM_PROVIDER: &str = "provider";
const LLM_MODEL: &str = "model";
const LLM_MONTHLY_CAP: &str = "monthly_cap";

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

    /// The folder the settings file lives in, also used for caches
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new(""))
    }

    pub fn my_address(&self) -> Result<Option<String>> {
        self.get(OLX_SECTION, MY_ADDRESS)
    }

    /// Stores the address, or removes it when `address` is `None`. Other settings are kept.
    pub fn set_my_address(&self, address: Option<&str>) -> Result<()> {
        self.set(OLX_SECTION, MY_ADDRESS, address)
    }

    /// The `OpenRouter` provider prefix, e.g. `anthropic`
    pub fn llm_provider(&self) -> Result<Option<String>> {
        self.get(LLM_SECTION, LLM_PROVIDER)
    }

    pub fn set_llm_provider(&self, provider: Option<&str>) -> Result<()> {
        self.set(LLM_SECTION, LLM_PROVIDER, provider)
    }

    /// The pinned `OpenRouter` model id; `None` means pick the cheapest automatically
    pub fn llm_model(&self) -> Result<Option<String>> {
        self.get(LLM_SECTION, LLM_MODEL)
    }

    pub fn set_llm_model(&self, model: Option<&str>) -> Result<()> {
        self.set(LLM_SECTION, LLM_MODEL, model)
    }

    /// The monthly LLM usage cap, e.g. `2.50 eur` or `200 requests`; `None` means no cap
    pub fn llm_monthly_cap(&self) -> Result<Option<String>> {
        self.get(LLM_SECTION, LLM_MONTHLY_CAP)
    }

    pub fn set_llm_monthly_cap(&self, cap: Option<&str>) -> Result<()> {
        self.set(LLM_SECTION, LLM_MONTHLY_CAP, cap)
    }

    fn get(&self, section: &str, key: &str) -> Result<Option<String>> {
        let table = self.read()?;
        Ok(table
            .get(section)
            .and_then(|section| section.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    fn set(&self, section: &str, key: &str, value: Option<&str>) -> Result<()> {
        let mut table = self.read()?;
        let entries = table
            .entry(section)
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .with_context(|| format!("[{section}] in {} is not a table", self.path.display()))?;
        match value {
            Some(value) => {
                entries.insert(key.to_owned(), Value::String(value.to_owned()));
            }
            None => {
                entries.remove(key);
            }
        }
        self.write(&table)
    }

    /// The whole `[olx]` section; empty when the file or the section is missing
    pub fn olx_table(&self) -> Result<Table> {
        match self.read()?.remove(OLX_SECTION) {
            None => Ok(Table::new()),
            Some(Value::Table(olx)) => Ok(olx),
            Some(_) => bail!("[{OLX_SECTION}] in {} is not a table", self.path.display()),
        }
    }

    /// Replaces the `[olx]` section and keeps every other section
    pub fn save_olx_table(&self, olx: Table) -> Result<()> {
        let mut table = self.read()?;
        table.insert(OLX_SECTION.to_owned(), Value::Table(olx));
        self.write(&table)
    }

    fn write(&self, table: &Table) -> Result<()> {
        let body = toml::to_string(table).context("Failed to format the settings")?;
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
    fn test_llm_settings_round_trip_beside_address() {
        let (_dir, store) = temp_store();

        store.set_my_address(Some("Porto")).unwrap();
        store.set_llm_provider(Some("anthropic")).unwrap();
        store.set_llm_model(Some("anthropic/x")).unwrap();
        store.set_llm_model(None).unwrap();
        store.set_llm_monthly_cap(Some("2.50 eur")).unwrap();

        assert_eq!(store.llm_provider().unwrap().as_deref(), Some("anthropic"));
        assert_eq!(store.llm_model().unwrap(), None);
        assert_eq!(store.llm_monthly_cap().unwrap().as_deref(), Some("2.50 eur"));
        assert_eq!(store.my_address().unwrap().as_deref(), Some("Porto"));
    }

    #[test]
    fn test_beside_uses_config_folder() {
        let store = SettingsStore::beside(Path::new("some/dir/config.toml"));
        assert_eq!(store.path(), Path::new("some/dir").join(SETTINGS_FILE));
    }

    #[test]
    fn test_olx_table_is_empty_when_missing() {
        let (_dir, store) = temp_store();
        assert!(store.olx_table().unwrap().is_empty());
    }

    #[test]
    fn test_saving_the_olx_table_keeps_other_sections() {
        let (_dir, store) = temp_store();
        std::fs::write(store.path(), "[extra]\nx = true\n").unwrap();
        let mut olx = Table::new();
        olx.insert("tone".to_owned(), Value::String("formal".to_owned()));

        store.save_olx_table(olx).unwrap();

        let table: Table = toml::from_str(&std::fs::read_to_string(store.path()).unwrap()).unwrap();
        assert_eq!(table["extra"]["x"].as_bool(), Some(true));
        assert_eq!(table["olx"]["tone"].as_str(), Some("formal"));
    }

    #[test]
    fn test_olx_table_that_is_not_a_table_is_an_error() {
        let (_dir, store) = temp_store();
        std::fs::write(store.path(), "olx = 3\n").unwrap();
        let err = store.olx_table().unwrap_err();
        assert!(err.to_string().contains("is not a table"), "{err}");
    }
}
