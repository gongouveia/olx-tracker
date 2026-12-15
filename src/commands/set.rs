use std::io::{BufRead, Write};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};

use olx_tracker::auth::{CredentialStore, jwt};
use olx_tracker::{Config, Secret};

pub const ACCESS_TOKEN_KEY: &str = "olx.access_token";

pub fn cmd_set(
    store: &CredentialStore,
    config: &Config,
    key: &str,
    value: Option<String>,
) -> Result<()> {
    if key != ACCESS_TOKEN_KEY {
        bail!("Unknown setting {key:?}. Settable: {ACCESS_TOKEN_KEY}");
    }
    // Without a value the token is read from stdin, which keeps it out of shell history
    let raw = match value {
        Some(value) => value,
        None => read_line("Paste the OLX access token, then press Enter: ")?,
    };
    let token = parse_token(&raw)?;
    println!("{}", save_token(store, config, &token, Utc::now())?);
    Ok(())
}

fn read_line(prompt: &str) -> Result<String> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).context("Failed to read the token")?;
    Ok(line)
}

/// Accepts the token as copied from the browser's developer tools, with or without a `Bearer ` prefix
fn parse_token(raw: &str) -> Result<Secret> {
    let trimmed = raw.trim();
    let token = trimmed.strip_prefix("Bearer ").unwrap_or(trimmed).trim();
    if token.is_empty() {
        bail!("The token is empty");
    }
    if !token.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("The token contains spaces or line breaks: copy it again as one piece");
    }
    Ok(Secret::new(token))
}

/// Saves the token and says until when it works. Refuses one that has already expired.
pub fn save_token(
    store: &CredentialStore,
    config: &Config,
    token: &Secret,
    now: DateTime<Utc>,
) -> Result<String> {
    let expires = jwt::expires_at(token.expose());
    if let Some(expired_at) = expires.filter(|at| *at <= now) {
        bail!("This token expired at {expired_at}. Copy a fresh one, or run `olx-tracker login`");
    }
    store.save_access_token(token)?;

    let mut message = format!("Saved the OLX access token to {}.", store.path().display());
    match expires {
        Some(at) => message.push_str(&format!(
            " It works until {} UTC ({} min from now); after that searches run without it.",
            at.format("%Y-%m-%d %H:%M"),
            (at - now).num_minutes()
        )),
        None => message.push_str(" Its expiry date is unknown."),
    }
    if config.auth.bearer_token.is_some() {
        message.push_str(
            "\nNote: [auth] bearer_token in the config file is set and takes precedence; \
             remove it to use this token.",
        );
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use olx_tracker::auth::CREDENTIALS_FILE;

    fn jwt_expiring(at: DateTime<Utc>) -> String {
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, at.timestamp()));
        format!("e30.{payload}.sig")
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    fn temp_store() -> (tempfile::TempDir, CredentialStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));
        (dir, store)
    }

    #[test]
    fn test_parse_token_accepts_devtools_copies() {
        assert_eq!(parse_token("  abc.def.ghi\n").unwrap().expose(), "abc.def.ghi");
        assert_eq!(parse_token("Bearer abc.def.ghi").unwrap().expose(), "abc.def.ghi");
    }

    #[test]
    fn test_parse_token_rejects_empty_and_broken() {
        assert!(parse_token("  \n").unwrap_err().to_string().contains("empty"));
        assert!(parse_token("abc\ndef").unwrap_err().to_string().contains("one piece"));
    }

    #[test]
    fn test_set_rejects_unknown_key() {
        let (_dir, store) = temp_store();
        let err =
            cmd_set(&store, &Config::minimal(), "olx.password", Some("x".into())).unwrap_err();
        assert!(err.to_string().contains("Unknown setting"), "{err}");
        assert!(!store.path().exists());
    }

    #[test]
    fn test_set_saves_token() {
        let (_dir, store) = temp_store();
        cmd_set(&store, &Config::minimal(), ACCESS_TOKEN_KEY, Some("Bearer opaque".into()))
            .unwrap();
        assert_eq!(store.access_token().unwrap().unwrap().expose(), "opaque");
    }

    #[test]
    fn test_save_reports_expiry() {
        let (_dir, store) = temp_store();
        let token = Secret::new(jwt_expiring(now() + chrono::TimeDelta::minutes(20)));

        let message = save_token(&store, &Config::minimal(), &token, now()).unwrap();

        assert!(message.contains("(20 min from now)"), "{message}");
        assert!(!message.contains(token.expose()), "{message}");
    }

    #[test]
    fn test_save_refuses_expired_token() {
        let (_dir, store) = temp_store();
        let token = Secret::new(jwt_expiring(now() - chrono::TimeDelta::minutes(1)));

        let err = save_token(&store, &Config::minimal(), &token, now()).unwrap_err();

        assert!(err.to_string().contains("expired"), "{err}");
        assert!(!store.path().exists());
    }

    #[test]
    fn test_save_warns_when_config_token_wins() {
        let (_dir, store) = temp_store();
        let mut config = Config::minimal();
        config.auth.bearer_token = Some("from-config".into());

        let message = save_token(&store, &config, &Secret::new("opaque"), now()).unwrap();

        assert!(message.contains("Its expiry date is unknown"), "{message}");
        assert!(message.contains("takes precedence"), "{message}");
    }
}
