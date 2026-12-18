//! The stored LLM connection: checking what the user types in, shared by `set` and the
//! settings page, and turning the stored key, provider, model and cap into a ready client.

use std::path::Path;

use anyhow::{Context, Result, bail};

use super::API_KEY_PREFIX;
use super::client::{ChatMessage, OpenRouterClient, ResolvedModel};
use super::models::{ModelCache, cheapest_model, fallback_model};
use super::usage::{UsageCap, UsageGuard, current_month};
use crate::api::RetryPolicy;
use crate::auth::CredentialStore;
use crate::secret::Secret;
use crate::settings::SettingsStore;

pub const API_KEY_SETTING: &str = "llm.api_key";
pub const PROVIDER_SETTING: &str = "llm.provider";
pub const MODEL_SETTING: &str = "llm.model";
pub const AUTO_SUFFIX: &str = " (auto, cheapest)";
const TEST_PROMPT: &str = "Reply with OK";
const TEST_MAX_TOKENS: u32 = 5;
const MASK_TAIL_CHARS: usize = 4;
const ELLIPSIS: char = '…';

/// A typed-in `OpenRouter` key; `None` for an empty value, which clears it. Errors never quote it.
pub fn parse_api_key(raw: &str) -> Result<Option<Secret>> {
    let key = raw.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if !key.starts_with(API_KEY_PREFIX) || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        bail!("An OpenRouter API key starts with {API_KEY_PREFIX:?} and has no spaces");
    }
    Ok(Some(Secret::new(key)))
}

/// A provider prefix such as `anthropic`; `None` for an empty value
pub fn parse_provider(raw: &str) -> Result<Option<&str>> {
    let provider = raw.trim();
    if provider.is_empty() {
        return Ok(None);
    }
    let valid = provider.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        bail!("The provider is a lowercase OpenRouter prefix such as anthropic or openai");
    }
    Ok(Some(provider))
}

/// A pinned model id; `None` for an empty value, which goes back to the automatic choice
pub fn parse_model(raw: &str) -> Result<Option<&str>> {
    let model = raw.trim();
    if model.is_empty() {
        return Ok(None);
    }
    if !model.contains('/') || model.chars().any(char::is_whitespace) {
        bail!("The model is an OpenRouter id such as anthropic/claude-haiku-5.5");
    }
    Ok(Some(model))
}

/// What the UI shows of a saved key: the prefix and the last four characters, e.g. `sk-or-…abcd`
pub fn mask_key(key: &Secret) -> String {
    let chars: Vec<char> = key.expose().chars().collect();
    let tail_start = chars.len().saturating_sub(MASK_TAIL_CHARS).max(API_KEY_PREFIX.len());
    let tail: String = chars.get(tail_start..).unwrap_or_default().iter().collect();
    format!("{API_KEY_PREFIX}{ELLIPSIS}{tail}")
}

/// The stored monthly cap; `None` when there is none
pub fn monthly_cap(settings: &SettingsStore) -> Result<Option<UsageCap>> {
    settings
        .llm_monthly_cap()?
        .map(|raw| raw.parse::<UsageCap>().context("llm.monthly_cap in settings.toml is invalid"))
        .transpose()
}

/// The usage guard for the stored cap, kept beside `settings.toml`
pub fn usage_guard(settings: &SettingsStore) -> Result<UsageGuard> {
    Ok(UsageGuard::in_dir(settings.dir(), monthly_cap(settings)?))
}

/// The pinned model, or the auto choice from the cached list (whatever its age) or the
/// fallback constant. Never touches the network, so a page can show it.
pub fn offline_model(settings: &SettingsStore) -> Result<Option<ResolvedModel>> {
    if let Some(id) = settings.llm_model()? {
        return Ok(Some(ResolvedModel { id, auto: false }));
    }
    let Some(provider) = settings.llm_provider()? else {
        return Ok(None);
    };
    let models = ModelCache::in_dir(settings.dir()).load_any().unwrap_or_default();
    let id = cheapest_model(&models, &provider)
        .map(|model| model.id.clone())
        .or_else(|| fallback_model(&provider).map(str::to_owned));
    Ok(id.map(|id| ResolvedModel { id, auto: true }))
}

/// The stored key, provider and pinned model, once both the key and the provider are set
pub struct LlmSetup {
    api_key: Secret,
    provider: String,
    pinned: Option<String>,
    usage: UsageGuard,
}

impl LlmSetup {
    pub fn load(credentials: &CredentialStore, settings: &SettingsStore) -> Result<Option<Self>> {
        let Some(api_key) = credentials.llm_api_key()? else {
            return Ok(None);
        };
        let Some(provider) = settings.llm_provider()? else {
            return Ok(None);
        };
        Ok(Some(Self {
            api_key,
            provider,
            pinned: settings.llm_model()?,
            usage: usage_guard(settings)?,
        }))
    }

    /// A client that counts its requests against the cap, with the model to use
    pub async fn resolve(
        self,
        dir: &Path,
        retry: RetryPolicy,
        base_url: &str,
    ) -> Result<(OpenRouterClient, ResolvedModel)> {
        let client = OpenRouterClient::new(self.api_key, retry)
            .with_base_url(base_url)
            .with_usage(self.usage);
        let cache = ModelCache::in_dir(dir);
        let now = chrono::Utc::now().timestamp();
        let model =
            client.resolve_model(&cache, &self.provider, self.pinned.as_deref(), now).await?;
        Ok((client, model))
    }
}

/// What `get llm.model` prints: the pinned model, the auto choice, or nothing when unset
pub async fn describe_model(
    credentials: &CredentialStore,
    settings: &SettingsStore,
    retry: RetryPolicy,
    base_url: &str,
) -> Result<Option<String>> {
    if let Some(pinned) = settings.llm_model()? {
        return Ok(Some(pinned));
    }
    let Some(setup) = LlmSetup::load(credentials, settings)? else {
        return Ok(None);
    };
    let (_, model) = setup.resolve(settings.dir(), retry, base_url).await?;
    Ok(Some(format!("{}{AUTO_SUFFIX}", model.id)))
}

/// Sends one tiny request, as `llm test` and the settings page's Test button do. Refuses
/// before touching the network once the monthly cap is reached.
pub async fn test_connection(
    credentials: &CredentialStore,
    settings: &SettingsStore,
    retry: RetryPolicy,
    base_url: &str,
) -> Result<String> {
    let setup = LlmSetup::load(credentials, settings)?.with_context(|| {
        format!(
            "Set {API_KEY_SETTING} and {PROVIDER_SETTING} first, e.g. \
             `olx-tracker set {API_KEY_SETTING}` and `olx-tracker set {PROVIDER_SETTING} anthropic`"
        )
    })?;
    setup.usage.check(&current_month())?;
    let (client, model) = setup.resolve(settings.dir(), retry, base_url).await?;
    client.chat(&model.id, &[ChatMessage::user(TEST_PROMPT)], TEST_MAX_TOKENS).await?;
    Ok(format!("Connected: {}", model.id))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::auth::CREDENTIALS_FILE;
    use crate::llm::models::tests::{model, sample_models};
    use crate::llm::usage::CapReached;
    use crate::settings::SETTINGS_FILE;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const RETRY: RetryPolicy =
        RetryPolicy { max_retries: 0, base_delay: Duration::ZERO, max_delay: Duration::ZERO };
    const CLOSED: &str = "http://127.0.0.1:1";
    const KEY: &str = "sk-or-v1-secret-key-wxyz";

    fn stores() -> (tempfile::TempDir, CredentialStore, SettingsStore) {
        let dir = tempfile::tempdir().unwrap();
        let credentials = CredentialStore::new(dir.path().join(CREDENTIALS_FILE));
        let settings = SettingsStore::new(dir.path().join(SETTINGS_FILE));
        (dir, credentials, settings)
    }

    fn configure(credentials: &CredentialStore, settings: &SettingsStore) {
        credentials.set_llm_api_key(Some(&Secret::new(KEY))).unwrap();
        settings.set_llm_provider(Some("anthropic")).unwrap();
    }

    fn models() -> serde_json::Value {
        serde_json::json!({"data": [
            model("anthropic/big", "0.001", "0.001", 1),
            model("anthropic/small", "0.0001", "0.0001", 1),
        ]})
    }

    async fn openrouter() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models()))
            .mount(&server)
            .await;
        server
    }

    #[test]
    fn test_parse_api_key() {
        assert_eq!(parse_api_key(&format!(" {KEY}\n")).unwrap(), Some(Secret::new(KEY)));
        assert_eq!(parse_api_key("  ").unwrap(), None);
        for bad in ["sk-ant-hidden-key", "sk-or-abc hidden-key"] {
            let err = parse_api_key(bad).unwrap_err().to_string();
            assert!(err.contains("sk-or-") && !err.contains("hidden"), "{err}");
        }
    }

    #[test]
    fn test_parse_provider_and_model() {
        assert_eq!(parse_provider(" anthropic ").unwrap(), Some("anthropic"));
        assert_eq!(parse_provider("").unwrap(), None);
        assert!(parse_provider("Anthropic/").is_err());
        assert_eq!(parse_model("openai/gpt-5-nano").unwrap(), Some("openai/gpt-5-nano"));
        assert_eq!(parse_model(" ").unwrap(), None);
        assert!(parse_model("haiku").is_err());
    }

    #[test]
    fn test_mask_shows_prefix_and_last_four_only() {
        assert_eq!(mask_key(&Secret::new(KEY)), "sk-or-…wxyz");
        assert_eq!(mask_key(&Secret::new("sk-or-ab")), "sk-or-…ab");
    }

    #[test]
    fn test_offline_model_prefers_pin_then_cache_then_fallback() {
        let (dir, _credentials, settings) = stores();
        assert_eq!(offline_model(&settings).unwrap(), None);

        settings.set_llm_provider(Some("anthropic")).unwrap();
        let fallback = offline_model(&settings).unwrap();
        ModelCache::in_dir(dir.path()).save(&sample_models(), 1).unwrap();
        let cached = offline_model(&settings).unwrap();
        settings.set_llm_model(Some("anthropic/claude-sonnet")).unwrap();
        let pinned = offline_model(&settings).unwrap();

        let auto = |id: &str| Some(ResolvedModel { id: id.into(), auto: true });
        assert_eq!(fallback, auto(fallback_model("anthropic").unwrap()));
        assert_eq!(cached, auto("anthropic/claude-haiku"));
        assert_eq!(
            pinned,
            Some(ResolvedModel { id: "anthropic/claude-sonnet".into(), auto: false })
        );
    }

    #[test]
    fn test_invalid_stored_cap_is_an_error() {
        let (_dir, _credentials, settings) = stores();
        settings.set_llm_monthly_cap(Some("lots")).unwrap();
        assert!(monthly_cap(&settings).is_err());
    }

    #[tokio::test]
    async fn test_describe_model_without_setup_is_none() {
        let (_dir, credentials, settings) = stores();
        assert_eq!(describe_model(&credentials, &settings, RETRY, CLOSED).await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_describe_model_shows_pin_or_auto_choice() {
        let server = openrouter().await;
        let (_dir, credentials, settings) = stores();
        configure(&credentials, &settings);

        let auto = describe_model(&credentials, &settings, RETRY, &server.uri()).await.unwrap();
        settings.set_llm_model(Some("anthropic/big")).unwrap();
        let pinned = describe_model(&credentials, &settings, RETRY, &server.uri()).await.unwrap();

        assert_eq!(auto.as_deref(), Some("anthropic/small (auto, cheapest)"));
        assert_eq!(pinned.as_deref(), Some("anthropic/big"));
    }

    #[tokio::test]
    async fn test_connection_test_reports_model_and_counts_the_request() {
        let server = openrouter().await;
        let reply = serde_json::json!({"choices": [{"message": {"content": "OK"}}]});
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, credentials, settings) = stores();
        configure(&credentials, &settings);

        let message = test_connection(&credentials, &settings, RETRY, &server.uri()).await.unwrap();

        assert_eq!(message, "Connected: anthropic/small");
        assert_eq!(usage_guard(&settings).unwrap().ledger.load(&current_month()).requests, 1);
    }

    #[tokio::test]
    async fn test_connection_test_without_key_explains_setup() {
        let (_dir, credentials, settings) = stores();
        let err = test_connection(&credentials, &settings, RETRY, CLOSED).await.unwrap_err();
        assert!(err.to_string().contains("first"), "{err}");
    }

    #[tokio::test]
    async fn test_connection_test_at_the_cap_sends_nothing() {
        let server = MockServer::start().await;
        let (_dir, credentials, settings) = stores();
        configure(&credentials, &settings);
        settings.set_llm_monthly_cap(Some("1 requests")).unwrap();
        usage_guard(&settings).unwrap().ledger.record(&current_month(), 0.0).unwrap();

        let err = test_connection(&credentials, &settings, RETRY, &server.uri()).await.unwrap_err();

        assert!(err.downcast_ref::<CapReached>().is_some(), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}
