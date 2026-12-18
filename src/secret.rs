//! A string that must never reach logs, error messages or `{:?}` output.

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const REDACTED: &str = "Secret([REDACTED])";

/// Suffix of a variable that names a file holding the secret, e.g. a Docker secret
pub const FILE_ENV_SUFFIX: &str = "_FILE";

/// Holds a credential (token, API key, webhook URL with an embedded token).
///
/// It has no `Display` and no `Serialize`, and its `Debug` prints a placeholder, so formatting a
/// struct that contains one cannot leak the value. Call [`Secret::expose`] only at the point where
/// the value is sent to the service it belongs to.
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Compares in time that depends only on the lengths, so response timing does not reveal
    /// how many leading characters of a guess were right.
    pub fn matches(&self, candidate: &str) -> bool {
        let expected = self.0.as_bytes();
        let candidate = candidate.as_bytes();
        let diff = expected.iter().zip(candidate).fold(0u8, |acc, (a, b)| acc | (a ^ b));
        expected.len() == candidate.len() && diff == 0
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

/// Reads a secret from a file such as `/run/secrets/<name>`, without its trailing newline
pub fn read_secret_file(path: &Path) -> Result<Secret> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read secret file {}", path.display()))?;
    let value = content.trim_end_matches(['\r', '\n']);
    if value.is_empty() {
        bail!("Secret file {} is empty", path.display());
    }
    Ok(Secret::new(value))
}

/// The secret in the file named by `<var>_FILE`, or `None` when that variable is unset
pub fn secret_from_env_file(var: &str) -> Result<Option<Secret>> {
    std::env::var_os(format!("{var}{FILE_ENV_SUFFIX}"))
        .map(|path| read_secret_file(Path::new(&path)))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Holder {
        token: Option<Secret>,
    }

    #[test]
    fn test_debug_never_prints_the_value() {
        let secret = Secret::new("eyJhbGciOiJSUzI1NiJ9.payload.signature");
        assert_eq!(format!("{secret:?}"), REDACTED);
        assert_eq!(format!("{secret:#?}"), REDACTED);
    }

    #[test]
    fn test_debug_of_containing_struct_is_redacted() {
        let holder: Holder = toml::from_str(r#"token = "super-secret-value""#).unwrap();
        let printed = format!("{holder:?}");
        assert!(!printed.contains("super-secret-value"), "{printed}");
        assert_eq!(holder.token.unwrap().expose(), "super-secret-value");
    }

    #[test]
    fn test_matches() {
        let secret = Secret::new("key-123");
        assert!(secret.matches("key-123"));
        assert!(!secret.matches("key-124"));
        assert!(!secret.matches("key-12"));
        assert!(!secret.matches("key-1234"));
        assert!(!secret.matches(""));
    }

    #[test]
    fn test_secret_file_is_read_without_the_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, "test_key\r\n").unwrap();

        let secret = read_secret_file(&path).unwrap();

        assert_eq!(secret.expose(), "test_key");
        assert!(!format!("{secret:?}").contains("test_key"));
    }

    #[test]
    fn test_empty_or_missing_secret_file_is_an_error_naming_only_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty");
        std::fs::write(&empty, "\n").unwrap();

        let empty_err = format!("{:?}", read_secret_file(&empty).unwrap_err());
        let missing_err = format!("{:?}", read_secret_file(&dir.path().join("none")).unwrap_err());

        assert!(empty_err.contains("is empty"), "{empty_err}");
        assert!(missing_err.contains("Failed to read secret file"), "{missing_err}");
    }

    #[test]
    fn test_unset_file_variable_gives_no_secret() {
        let secret = secret_from_env_file("OLX_TRACKER_TEST_VARIABLE_THAT_IS_NEVER_SET").unwrap();

        assert!(secret.is_none());
    }
}
