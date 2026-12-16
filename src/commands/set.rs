use std::io::{BufRead, Write};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};

use olx_tracker::api::RetryPolicy;
use olx_tracker::auth::{CredentialStore, jwt};
use olx_tracker::llm::API_KEY_PREFIX;
use olx_tracker::llm::client::OPENROUTER_BASE_URL;
use olx_tracker::notify::google_chat::validate_webhook_url;
use olx_tracker::settings::SettingsStore;
use olx_tracker::{Config, Secret};

pub const ACCESS_TOKEN_KEY: &str = "olx.access_token";
pub const MY_ADDRESS_KEY: &str = "olx.my_address";
pub const GOOGLE_CHAT_KEY: &str = "olx.google_chat";
pub const LLM_API_KEY_KEY: &str = "llm.api_key";
pub const LLM_PROVIDER_KEY: &str = "llm.provider";
pub const LLM_MODEL_KEY: &str = "llm.model";
const KNOWN_KEYS: &str =
    "olx.access_token, olx.my_address, olx.google_chat, llm.api_key, llm.provider, llm.model";
const READABLE_KEYS: &str = "olx.my_address, llm.provider, llm.model";
const MAX_ADDRESS_CHARS: usize = 100;

/// Where `set` and `get` keep their values: secrets and plain settings live in separate files
pub struct Stores {
    pub credentials: CredentialStore,
    pub settings: SettingsStore,
}

pub fn cmd_set(stores: &Stores, config: &Config, key: &str, value: Option<String>) -> Result<()> {
    let message = match key {
        ACCESS_TOKEN_KEY => {
            // Without a value the token is read from stdin, which keeps it out of shell history
            let raw = match value {
                Some(value) => value,
                None => read_line("Paste the OLX access token, then press Enter: ")?,
            };
            save_token(&stores.credentials, config, &parse_token(&raw)?, Utc::now())?
        }
        MY_ADDRESS_KEY => {
            let raw = match value {
                Some(value) => value,
                None => read_line("Your town or area (empty to clear), then press Enter: ")?,
            };
            save_address(&stores.settings, &raw)?
        }
        GOOGLE_CHAT_KEY => {
            let raw = match value {
                Some(value) => value,
                None => read_line("Paste the Google Chat webhook URL (empty to clear): ")?,
            };
            save_google_chat(&stores.credentials, &raw)?
        }
        LLM_API_KEY_KEY => {
            let raw = match value {
                Some(value) => value,
                None => read_line("Paste the OpenRouter API key (empty to clear): ")?,
            };
            save_llm_api_key(&stores.credentials, &raw)?
        }
        LLM_PROVIDER_KEY => save_llm_provider(&stores.settings, &value.unwrap_or_default())?,
        LLM_MODEL_KEY => save_llm_model(&stores.settings, &value.unwrap_or_default())?,
        _ => bail!("Unknown setting {key:?}. Settable: {KNOWN_KEYS}"),
    };
    println!("{message}");
    Ok(())
}

pub async fn cmd_get(stores: &Stores, key: &str, retry: RetryPolicy) -> Result<()> {
    let value = if key == LLM_MODEL_KEY {
        super::llm::describe_model(stores, retry, OPENROUTER_BASE_URL).await?
    } else {
        get_value(stores, key)?
    };
    if let Some(value) = value {
        println!("{value}");
    }
    Ok(())
}

/// The stored value, or `None` when it is unset. Secrets are never returned.
fn get_value(stores: &Stores, key: &str) -> Result<Option<String>> {
    match key {
        MY_ADDRESS_KEY => stores.settings.my_address(),
        LLM_PROVIDER_KEY => stores.settings.llm_provider(),
        ACCESS_TOKEN_KEY | GOOGLE_CHAT_KEY | LLM_API_KEY_KEY => bail!(
            "{key} is a secret and is never printed. Run `olx-tracker set {key}` to replace it"
        ),
        _ => bail!("Unknown setting {key:?}. Readable: {READABLE_KEYS}"),
    }
}

fn read_line(prompt: &str) -> Result<String> {
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).context("Failed to read the value")?;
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

/// Saves the address the negotiation templates offer to ship to; an empty value clears it
fn save_address(store: &SettingsStore, raw: &str) -> Result<String> {
    let address = raw.trim();
    if address.is_empty() {
        store.set_my_address(None)?;
        return Ok(format!("Cleared {MY_ADDRESS_KEY}. Messages will not mention where you are."));
    }
    if address.chars().any(char::is_control) {
        bail!("The address must be one line");
    }
    if address.chars().count() > MAX_ADDRESS_CHARS {
        bail!(
            "The address is longer than {MAX_ADDRESS_CHARS} characters: a town or area is enough"
        );
    }
    store.set_my_address(Some(address))?;
    Ok(format!(
        "Saved {MY_ADDRESS_KEY} = {address:?} to {}.\n\
         Sellers see it in shipping messages (\"portes incluídos para {address}\"): \
         a town or area is enough, never your street or door number.",
        store.path().display()
    ))
}

/// Saves the Google Chat webhook URL as a secret; an empty value clears it
fn save_google_chat(store: &CredentialStore, raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        store.set_google_chat(None)?;
        return Ok(format!("Cleared {GOOGLE_CHAT_KEY}."));
    }
    let url = validate_webhook_url(raw)?;
    store.set_google_chat(Some(&url))?;
    Ok(format!("Saved {GOOGLE_CHAT_KEY} to {}.", store.path().display()))
}

/// Saves the `OpenRouter` API key as a secret; an empty value clears it. Errors never quote it.
fn save_llm_api_key(store: &CredentialStore, raw: &str) -> Result<String> {
    let key = raw.trim();
    if key.is_empty() {
        store.set_llm_api_key(None)?;
        return Ok(format!("Cleared {LLM_API_KEY_KEY}."));
    }
    if !key.starts_with(API_KEY_PREFIX) || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        bail!("An OpenRouter API key starts with {API_KEY_PREFIX:?} and has no spaces");
    }
    store.set_llm_api_key(Some(&Secret::new(key)))?;
    Ok(format!("Saved {LLM_API_KEY_KEY} to {}.", store.path().display()))
}

/// Saves the `OpenRouter` provider prefix, e.g. `anthropic`; an empty value clears it
fn save_llm_provider(store: &SettingsStore, raw: &str) -> Result<String> {
    let provider = raw.trim();
    if provider.is_empty() {
        store.set_llm_provider(None)?;
        return Ok(format!("Cleared {LLM_PROVIDER_KEY}."));
    }
    let valid = provider.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        bail!("The provider is a lowercase OpenRouter prefix such as anthropic or openai");
    }
    store.set_llm_provider(Some(provider))?;
    Ok(format!(
        "Saved {LLM_PROVIDER_KEY} = {provider:?}. Its cheapest model is used unless {LLM_MODEL_KEY} is set."
    ))
}

/// Pins an `OpenRouter` model id; an empty value goes back to the automatic, cheapest choice
fn save_llm_model(store: &SettingsStore, raw: &str) -> Result<String> {
    let model = raw.trim();
    if model.is_empty() {
        store.set_llm_model(None)?;
        return Ok(format!(
            "Cleared {LLM_MODEL_KEY}: the provider's cheapest model is picked automatically."
        ));
    }
    if !model.contains('/') || model.chars().any(char::is_whitespace) {
        bail!("The model is an OpenRouter id such as anthropic/claude-haiku-5.5");
    }
    store.set_llm_model(Some(model))?;
    Ok(format!("Saved {LLM_MODEL_KEY} = {model:?}."))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use olx_tracker::auth::CREDENTIALS_FILE;
    use olx_tracker::settings::SETTINGS_FILE;

    pub fn temp_stores() -> (tempfile::TempDir, Stores) {
        let dir = tempfile::tempdir().unwrap();
        let stores = Stores {
            credentials: CredentialStore::new(dir.path().join(CREDENTIALS_FILE)),
            settings: SettingsStore::new(dir.path().join(SETTINGS_FILE)),
        };
        (dir, stores)
    }

    #[test]
    fn test_set_rejects_unknown_key() {
        let (_dir, stores) = temp_stores();
        let err =
            cmd_set(&stores, &Config::minimal(), "olx.password", Some("x".into())).unwrap_err();
        assert!(err.to_string().contains("Unknown setting"), "{err}");
        assert!(!stores.credentials.path().exists());
        assert!(!stores.settings.path().exists());
    }

    #[test]
    fn test_set_then_get_address() {
        let (_dir, stores) = temp_stores();

        cmd_set(&stores, &Config::minimal(), MY_ADDRESS_KEY, Some("  Lisboa  ".into())).unwrap();

        assert_eq!(get_value(&stores, MY_ADDRESS_KEY).unwrap().as_deref(), Some("Lisboa"));
        assert!(!stores.credentials.path().exists());
    }

    #[test]
    fn test_empty_address_clears_it() {
        let (_dir, stores) = temp_stores();
        save_address(&stores.settings, "Porto").unwrap();

        let message = save_address(&stores.settings, " \n").unwrap();

        assert!(message.starts_with("Cleared"), "{message}");
        assert_eq!(get_value(&stores, MY_ADDRESS_KEY).unwrap(), None);
    }

    #[test]
    fn test_save_address_reports_what_sellers_see() {
        let (_dir, stores) = temp_stores();
        let message = save_address(&stores.settings, "Braga").unwrap();
        assert!(message.contains("portes incluídos para Braga"), "{message}");
    }

    #[test]
    fn test_save_address_rejects_bad_values() {
        let (_dir, stores) = temp_stores();
        let multiline = save_address(&stores.settings, "Rua X\nLisboa").unwrap_err();
        let long = save_address(&stores.settings, &"a".repeat(MAX_ADDRESS_CHARS + 1)).unwrap_err();
        assert!(multiline.to_string().contains("one line"), "{multiline}");
        assert!(long.to_string().contains("town or area"), "{long}");
        assert!(!stores.settings.path().exists());
    }

    #[test]
    fn test_get_unset_address_is_none() {
        let (_dir, stores) = temp_stores();
        assert_eq!(get_value(&stores, MY_ADDRESS_KEY).unwrap(), None);
    }

    const CHAT_URL: &str =
        "https://chat.googleapis.com/v1/spaces/AAAA/messages?key=k1&token=secret-token";

    #[test]
    fn test_set_saves_google_chat_as_secret() {
        let (_dir, stores) = temp_stores();

        cmd_set(&stores, &Config::minimal(), GOOGLE_CHAT_KEY, Some(format!(" {CHAT_URL}\n")))
            .unwrap();

        assert_eq!(stores.credentials.google_chat().unwrap().unwrap().expose(), CHAT_URL);
        assert!(!stores.settings.path().exists());
    }

    #[test]
    fn test_set_rejects_invalid_google_chat_url() {
        let (_dir, stores) = temp_stores();
        let raw = "https://example.com/v1/spaces/A/messages?key=k&token=secret-token";

        let err =
            cmd_set(&stores, &Config::minimal(), GOOGLE_CHAT_KEY, Some(raw.into())).unwrap_err();

        assert!(err.to_string().contains("must look like"), "{err}");
        assert!(!err.to_string().contains("secret-token"), "{err}");
        assert!(!stores.credentials.path().exists());
    }

    #[test]
    fn test_empty_google_chat_clears_it() {
        let (_dir, stores) = temp_stores();
        save_google_chat(&stores.credentials, CHAT_URL).unwrap();

        let message = save_google_chat(&stores.credentials, "  \n").unwrap();

        assert!(message.starts_with("Cleared"), "{message}");
        assert!(stores.credentials.google_chat().unwrap().is_none());
    }

    #[test]
    fn test_get_never_prints_google_chat() {
        let (_dir, stores) = temp_stores();
        save_google_chat(&stores.credentials, CHAT_URL).unwrap();

        let err = get_value(&stores, GOOGLE_CHAT_KEY).unwrap_err();

        assert!(err.to_string().contains("never printed"), "{err}");
        assert!(!err.to_string().contains("secret-token"), "{err}");
    }

    #[test]
    fn test_empty_google_chat_clears_it_and_keeps_token() {
        let (_dir, stores) = temp_stores();
        stores.credentials.save_access_token(&Secret::new("opaque")).unwrap();
        save_google_chat(&stores.credentials, CHAT_URL).unwrap();

        let message = save_google_chat(&stores.credentials, "  \n").unwrap();

        assert!(message.starts_with("Cleared"), "{message}");
        assert!(stores.credentials.google_chat().unwrap().is_none());
        assert_eq!(stores.credentials.access_token().unwrap().unwrap().expose(), "opaque");
    }

    #[test]
    fn test_get_never_prints_the_token() {
        let (_dir, stores) = temp_stores();
        stores.credentials.save_access_token(&Secret::new("opaque")).unwrap();

        let err = get_value(&stores, ACCESS_TOKEN_KEY).unwrap_err();

        assert!(err.to_string().contains("never printed"), "{err}");
        assert!(!err.to_string().contains("opaque"), "{err}");
    }

    #[test]
    fn test_get_rejects_unknown_key() {
        let (_dir, stores) = temp_stores();
        let err = get_value(&stores, "olx.password").unwrap_err();
        assert!(err.to_string().contains("Unknown setting"), "{err}");
    }

    const OR_KEY: &str = "sk-or-v1-secret-key-123";

    #[test]
    fn test_set_saves_llm_key_as_secret() {
        let (_dir, stores) = temp_stores();

        cmd_set(&stores, &Config::minimal(), LLM_API_KEY_KEY, Some(format!(" {OR_KEY}\n")))
            .unwrap();

        assert_eq!(stores.credentials.llm_api_key().unwrap().unwrap().expose(), OR_KEY);
        assert!(!stores.settings.path().exists());
    }

    #[test]
    fn test_set_rejects_llm_key_with_bad_prefix_and_writes_nothing() {
        let (_dir, stores) = temp_stores();

        let err =
            cmd_set(&stores, &Config::minimal(), LLM_API_KEY_KEY, Some("sk-ant-secret-key".into()))
                .unwrap_err();

        assert!(err.to_string().contains("sk-or-"), "{err}");
        assert!(!err.to_string().contains("secret-key"), "{err}");
        assert!(!stores.credentials.path().exists());
    }

    #[test]
    fn test_empty_llm_key_clears_it() {
        let (_dir, stores) = temp_stores();
        save_llm_api_key(&stores.credentials, OR_KEY).unwrap();

        let message = save_llm_api_key(&stores.credentials, " ").unwrap();

        assert!(message.starts_with("Cleared"), "{message}");
        assert!(stores.credentials.llm_api_key().unwrap().is_none());
    }

    #[test]
    fn test_get_never_prints_llm_key() {
        let (_dir, stores) = temp_stores();
        save_llm_api_key(&stores.credentials, OR_KEY).unwrap();

        let err = get_value(&stores, LLM_API_KEY_KEY).unwrap_err();

        assert!(err.to_string().contains("never printed"), "{err}");
        assert!(!err.to_string().contains(OR_KEY), "{err}");
    }

    #[test]
    fn test_provider_set_get_clear_and_validation() {
        let (_dir, stores) = temp_stores();

        cmd_set(&stores, &Config::minimal(), LLM_PROVIDER_KEY, Some(" anthropic ".into())).unwrap();
        let bad = cmd_set(&stores, &Config::minimal(), LLM_PROVIDER_KEY, Some("Anthropic/".into()))
            .unwrap_err();

        assert!(bad.to_string().contains("lowercase"), "{bad}");
        assert_eq!(get_value(&stores, LLM_PROVIDER_KEY).unwrap().as_deref(), Some("anthropic"));
        cmd_set(&stores, &Config::minimal(), LLM_PROVIDER_KEY, Some(String::new())).unwrap();
        assert_eq!(get_value(&stores, LLM_PROVIDER_KEY).unwrap(), None);
    }

    #[test]
    fn test_model_pin_validation_and_clear() {
        let (_dir, stores) = temp_stores();

        let bad = save_llm_model(&stores.settings, "haiku").unwrap_err();
        save_llm_model(&stores.settings, "openai/gpt-5-nano").unwrap();
        let cleared = save_llm_model(&stores.settings, "").unwrap();

        assert!(bad.to_string().contains("OpenRouter id"), "{bad}");
        assert!(cleared.contains("automatically"), "{cleared}");
        assert_eq!(stores.settings.llm_model().unwrap(), None);
    }

    fn jwt_expiring(at: DateTime<Utc>) -> String {
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, at.timestamp()));
        format!("e30.{payload}.sig")
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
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
    fn test_set_saves_token() {
        let (_dir, stores) = temp_stores();
        let store = &stores.credentials;
        cmd_set(&stores, &Config::minimal(), ACCESS_TOKEN_KEY, Some("Bearer opaque".into()))
            .unwrap();
        assert_eq!(store.access_token().unwrap().unwrap().expose(), "opaque");
    }

    #[test]
    fn test_save_reports_expiry() {
        let (_dir, stores) = temp_stores();
        let store = &stores.credentials;
        let token = Secret::new(jwt_expiring(now() + chrono::TimeDelta::minutes(20)));

        let message = save_token(store, &Config::minimal(), &token, now()).unwrap();

        assert!(message.contains("(20 min from now)"), "{message}");
        assert!(!message.contains(token.expose()), "{message}");
    }

    #[test]
    fn test_save_refuses_expired_token() {
        let (_dir, stores) = temp_stores();
        let store = &stores.credentials;
        let token = Secret::new(jwt_expiring(now() - chrono::TimeDelta::minutes(1)));

        let err = save_token(store, &Config::minimal(), &token, now()).unwrap_err();

        assert!(err.to_string().contains("expired"), "{err}");
        assert!(!store.path().exists());
    }

    #[test]
    fn test_save_warns_when_config_token_wins() {
        let (_dir, stores) = temp_stores();
        let store = &stores.credentials;
        let mut config = Config::minimal();
        config.auth.bearer_token = Some("from-config".into());

        let message = save_token(store, &config, &Secret::new("opaque"), now()).unwrap();

        assert!(message.contains("Its expiry date is unknown"), "{message}");
        assert!(message.contains("takes precedence"), "{message}");
    }
}
