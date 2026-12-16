use anyhow::{Context, Result};

use olx_tracker::Secret;
use olx_tracker::api::RetryPolicy;
use olx_tracker::llm::client::OPENROUTER_BASE_URL;
use olx_tracker::llm::{ChatMessage, ModelCache, OpenRouterClient, ResolvedModel};

use super::set::{LLM_API_KEY_KEY, LLM_PROVIDER_KEY, Stores};

const TEST_PROMPT: &str = "Reply with OK";
const TEST_MAX_TOKENS: u32 = 5;
const AUTO_SUFFIX: &str = " (auto, cheapest)";

/// The stored key, provider and pinned model, once both the key and the provider are set
struct LlmSetup {
    api_key: Secret,
    provider: String,
    pinned: Option<String>,
}

impl LlmSetup {
    fn load(stores: &Stores) -> Result<Option<Self>> {
        let Some(api_key) = stores.credentials.llm_api_key()? else {
            return Ok(None);
        };
        let Some(provider) = stores.settings.llm_provider()? else {
            return Ok(None);
        };
        Ok(Some(Self { api_key, provider, pinned: stores.settings.llm_model()? }))
    }

    async fn resolve(
        self,
        stores: &Stores,
        retry: RetryPolicy,
        base_url: &str,
    ) -> Result<(OpenRouterClient, ResolvedModel)> {
        let client = OpenRouterClient::new(self.api_key, retry).with_base_url(base_url);
        let cache = ModelCache::in_dir(stores.settings.dir());
        let now = chrono::Utc::now().timestamp();
        let model =
            client.resolve_model(&cache, &self.provider, self.pinned.as_deref(), now).await?;
        Ok((client, model))
    }
}

/// What `get llm.model` prints: the pinned model, the auto choice, or nothing when unset
pub async fn describe_model(
    stores: &Stores,
    retry: RetryPolicy,
    base_url: &str,
) -> Result<Option<String>> {
    if let Some(pinned) = stores.settings.llm_model()? {
        return Ok(Some(pinned));
    }
    let Some(setup) = LlmSetup::load(stores)? else {
        return Ok(None);
    };
    let (_, model) = setup.resolve(stores, retry, base_url).await?;
    Ok(Some(format!("{}{AUTO_SUFFIX}", model.id)))
}

pub async fn cmd_llm_test(stores: &Stores, retry: RetryPolicy) -> Result<()> {
    let message = llm_test(stores, retry, OPENROUTER_BASE_URL).await?;
    println!("{message}");
    Ok(())
}

async fn llm_test(stores: &Stores, retry: RetryPolicy, base_url: &str) -> Result<String> {
    let setup = LlmSetup::load(stores)?.with_context(|| {
        format!(
            "Set {LLM_API_KEY_KEY} and {LLM_PROVIDER_KEY} first, e.g. \
             `olx-tracker set {LLM_API_KEY_KEY}` and `olx-tracker set {LLM_PROVIDER_KEY} anthropic`"
        )
    })?;
    let (client, model) = setup.resolve(stores, retry, base_url).await?;
    client.chat(&model.id, &[ChatMessage::user(TEST_PROMPT)], TEST_MAX_TOKENS).await?;
    Ok(format!("Connected: {}", model.id))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::commands::set::tests::temp_stores;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const RETRY: RetryPolicy =
        RetryPolicy { max_retries: 0, base_delay: Duration::ZERO, max_delay: Duration::ZERO };

    fn models() -> serde_json::Value {
        serde_json::json!({"data": [
            {"id": "anthropic/big", "created": 1, "pricing": {"prompt": "0.001", "completion": "0.001"},
             "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]}},
            {"id": "anthropic/small", "created": 1, "pricing": {"prompt": "0.0001", "completion": "0.0001"},
             "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]}}
        ]})
    }

    fn configure(stores: &Stores) {
        stores.credentials.set_llm_api_key(Some(&Secret::new("sk-or-v1-k"))).unwrap();
        stores.settings.set_llm_provider(Some("anthropic")).unwrap();
    }

    #[tokio::test]
    async fn test_describe_model_without_setup_is_none() {
        let (_dir, stores) = temp_stores();
        assert_eq!(describe_model(&stores, RETRY, "http://127.0.0.1:1").await.unwrap(), None);
    }

    #[tokio::test]
    async fn test_describe_model_shows_pin_or_auto_choice() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models()))
            .mount(&server)
            .await;
        let (_dir, stores) = temp_stores();
        configure(&stores);

        let auto = describe_model(&stores, RETRY, &server.uri()).await.unwrap();
        stores.settings.set_llm_model(Some("anthropic/big")).unwrap();
        let pinned = describe_model(&stores, RETRY, &server.uri()).await.unwrap();

        assert_eq!(auto.as_deref(), Some("anthropic/small (auto, cheapest)"));
        assert_eq!(pinned.as_deref(), Some("anthropic/big"));
    }

    #[tokio::test]
    async fn test_llm_test_reports_connected_model() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models()))
            .mount(&server)
            .await;
        let reply = serde_json::json!({"choices": [{"message": {"content": "OK"}}]});
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .expect(1)
            .mount(&server)
            .await;
        let (_dir, stores) = temp_stores();
        configure(&stores);

        let message = llm_test(&stores, RETRY, &server.uri()).await.unwrap();

        assert_eq!(message, "Connected: anthropic/small");
    }

    #[tokio::test]
    async fn test_llm_test_without_key_explains_setup() {
        let (_dir, stores) = temp_stores();
        let err = llm_test(&stores, RETRY, "http://127.0.0.1:1").await.unwrap_err();
        assert!(err.to_string().contains("first"), "{err}");
    }
}
