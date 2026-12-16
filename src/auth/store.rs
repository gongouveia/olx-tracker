//! `credentials.toml`: where `set` and `login` keep secret settings such as the OLX token, the
//! Google Chat webhook URL and the `OpenRouter` API key.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::secret::Secret;

pub const CREDENTIALS_FILE: &str = "credentials.toml";

const HEADER: &str =
    "# Written by olx-tracker. Holds credentials: never commit or share this file.\n";

#[derive(Deserialize)]
struct CredentialsFile {
    olx: Option<OlxCredentials>,
    llm: Option<LlmCredentials>,
}

#[derive(Default)]
struct Credentials {
    olx: OlxCredentials,
    llm: LlmCredentials,
}

#[derive(Deserialize, Default)]
struct LlmCredentials {
    api_key: Option<Secret>,
}

#[derive(Deserialize, Default)]
struct OlxCredentials {
    access_token: Option<Secret>,
    google_chat: Option<Secret>,
}

#[derive(Debug, Clone)]
pub struct CredentialStore {
    path: PathBuf,
}

impl CredentialStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The store kept in the same folder as the config file
    pub fn beside(config_path: &Path) -> Self {
        let dir = config_path.parent().unwrap_or_else(|| Path::new(""));
        Self::new(dir.join(CREDENTIALS_FILE))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn access_token(&self) -> Result<Option<Secret>> {
        Ok(self.load()?.olx.access_token)
    }

    /// Saves the OLX access token, keeping the other credentials in the file
    pub fn save_access_token(&self, token: &Secret) -> Result<()> {
        let mut credentials = self.load()?;
        credentials.olx.access_token = Some(token.clone());
        self.write(&credentials)
    }

    /// Whether an OLX access token is stored under `olx.access_token`. The value is never read out.
    pub fn has_olx_access_token(&self) -> Result<bool> {
        Ok(self.access_token()?.is_some())
    }

    /// The Google Chat webhook URL; its `key` and `token` query parameters are the credential
    pub fn google_chat(&self) -> Result<Option<Secret>> {
        Ok(self.load()?.olx.google_chat)
    }

    /// Saves the Google Chat webhook URL, or removes it when `url` is `None`
    pub fn set_google_chat(&self, url: Option<&Secret>) -> Result<()> {
        let mut credentials = self.load()?;
        credentials.olx.google_chat = url.cloned();
        self.write(&credentials)
    }

    /// The `OpenRouter` API key
    pub fn llm_api_key(&self) -> Result<Option<Secret>> {
        Ok(self.load()?.llm.api_key)
    }

    /// Saves the `OpenRouter` API key, or removes it when `key` is `None`
    pub fn set_llm_api_key(&self, key: Option<&Secret>) -> Result<()> {
        let mut credentials = self.load()?;
        credentials.llm.api_key = key.cloned();
        self.write(&credentials)
    }

    fn load(&self) -> Result<Credentials> {
        if !self.path.exists() {
            return Ok(Credentials::default());
        }
        let content = std::fs::read_to_string(&self.path)
            .with_context(|| format!("Failed to read {}", self.path.display()))?;
        // The parser's error quotes the offending line, which may hold the token: drop it
        let file: CredentialsFile = toml::from_str(&content)
            .map_err(|_| anyhow::anyhow!("{} is not valid TOML", self.path.display()))?;
        Ok(Credentials { olx: file.olx.unwrap_or_default(), llm: file.llm.unwrap_or_default() })
    }

    fn write(&self, credentials: &Credentials) -> Result<()> {
        let mut content = format!("{HEADER}[olx]\n");
        push_secret(&mut content, "access_token", credentials.olx.access_token.as_ref());
        push_secret(&mut content, "google_chat", credentials.olx.google_chat.as_ref());
        if let Some(key) = &credentials.llm.api_key {
            content.push_str("\n[llm]\n");
            push_secret(&mut content, "api_key", Some(key));
        }
        let mut file = owner_only_file(&self.path)
            .with_context(|| format!("Failed to write {}", self.path.display()))?;
        file.write_all(content.as_bytes())
            .with_context(|| format!("Failed to write {}", self.path.display()))
    }
}

fn push_secret(content: &mut String, name: &str, value: Option<&Secret>) {
    if let Some(value) = value {
        let quoted = toml::Value::String(value.expose().to_owned());
        content.push_str(&format!("{name} = {quoted}\n"));
    }
}

#[cfg(unix)]
fn owner_only_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // mode() applies only on create; tighten a file that already existed
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(file)
}

#[cfg(not(unix))]
fn owner_only_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://chat/x";

    #[test]
    fn test_missing_file_has_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));
        assert!(store.access_token().unwrap().is_none());
        assert!(!store.has_olx_access_token().unwrap());
    }

    #[test]
    fn test_access_token_round_trips_and_keeps_other_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));
        store.set_google_chat(Some(&Secret::new(URL))).unwrap();

        store.save_access_token(&Secret::new("first\"quoted\\token")).unwrap();
        store.save_access_token(&Secret::new("eyJ.second.token")).unwrap();

        assert_eq!(store.access_token().unwrap().unwrap().expose(), "eyJ.second.token");
        assert!(store.has_olx_access_token().unwrap());
        assert_eq!(store.google_chat().unwrap().unwrap().expose(), URL);
    }

    #[test]
    fn test_missing_file_has_no_webhook() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));
        assert!(store.google_chat().unwrap().is_none());
    }

    #[test]
    fn test_save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));

        store.set_google_chat(Some(&Secret::new("first\"quoted\\url"))).unwrap();
        store.set_google_chat(Some(&Secret::new(URL))).unwrap();

        assert_eq!(store.google_chat().unwrap().unwrap().expose(), URL);
        store.set_google_chat(None).unwrap();
        assert!(store.google_chat().unwrap().is_none());
    }

    #[test]
    fn test_llm_key_and_webhook_are_kept_independently() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));

        store.set_google_chat(Some(&Secret::new(URL))).unwrap();
        store.set_llm_api_key(Some(&Secret::new("sk-or-v1-abc"))).unwrap();
        store.set_google_chat(None).unwrap();

        assert_eq!(store.llm_api_key().unwrap().unwrap().expose(), "sk-or-v1-abc");
        store.set_llm_api_key(None).unwrap();
        assert!(store.llm_api_key().unwrap().is_none());
    }

    #[test]
    fn test_file_without_olx_section_has_no_webhook() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        std::fs::write(&path, "[other]\nkey = 1\n").unwrap();
        assert!(CredentialStore::new(path).google_chat().unwrap().is_none());
    }

    #[test]
    fn test_unknown_keys_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        std::fs::write(&path, "[olx]\naccess_token = \"t\"\ngoogle_chat = \"u\"\n").unwrap();
        assert_eq!(CredentialStore::new(path).google_chat().unwrap().unwrap().expose(), "u");
    }

    #[test]
    fn test_invalid_file_error_does_not_quote_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        std::fs::write(&path, "[olx]\ngoogle_chat = \"leaky-secret-value\n").unwrap();

        let err = CredentialStore::new(path).google_chat().unwrap_err();

        let printed = format!("{err:?}");
        assert!(printed.contains("is not valid TOML"), "{printed}");
        assert!(!printed.contains("leaky-secret-value"), "{printed}");
    }

    #[test]
    fn test_beside_uses_config_folder() {
        let store = CredentialStore::beside(Path::new("some/dir/config.toml"));
        assert_eq!(store.path(), Path::new("some/dir").join(CREDENTIALS_FILE));
        let store = CredentialStore::beside(Path::new("config.toml"));
        assert_eq!(store.path(), Path::new(CREDENTIALS_FILE));
    }

    #[cfg(unix)]
    #[test]
    fn test_saved_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        std::fs::write(&path, "").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        CredentialStore::new(&path).set_google_chat(Some(&Secret::new(URL))).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn test_file_without_olx_section_has_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CREDENTIALS_FILE);
        std::fs::write(&path, "[other]\nkey = 1\n").unwrap();
        assert!(CredentialStore::new(path).access_token().unwrap().is_none());
    }

    #[test]
    fn test_google_chat_and_token_are_kept_side_by_side() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));

        store.save_access_token(&Secret::new("tok")).unwrap();
        store.set_google_chat(Some(&Secret::new("https://chat/x"))).unwrap();
        store.save_access_token(&Secret::new("tok2")).unwrap();

        assert_eq!(store.google_chat().unwrap().unwrap().expose(), "https://chat/x");
        store.set_google_chat(None).unwrap();
        assert!(store.google_chat().unwrap().is_none());
        assert_eq!(store.access_token().unwrap().unwrap().expose(), "tok2");
    }
}
