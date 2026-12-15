//! A string that must never reach logs, error messages or `{:?}` output.

use std::fmt;

use serde::Deserialize;

const REDACTED: &str = "Secret([REDACTED])";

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
}
