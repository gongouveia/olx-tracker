//! A small `OpenRouter` client: the model list and OpenAI-format chat completions.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};

use super::models::{ModelCache, ModelInfo, ModelsResponse, cheapest_model, fallback_model};
use super::usage::{UsageGuard, current_month};
use crate::api::RetryPolicy;
use crate::api::client::send_with_retry;
use crate::secret::Secret;

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const REFERER: &str = "https://github.com/gongouveia/olx-tracker";
pub const TITLE: &str = "olx-tracker";
const SERVICE: &str = "OpenRouter";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user".to_owned(), content: content.into() }
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    max_tokens: u32,
    temperature: f32,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
struct TokenUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

#[derive(Deserialize)]
struct Choice {
    message: ReplyMessage,
}

#[derive(Deserialize)]
struct ReplyMessage {
    content: Option<String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    message: String,
}

/// The model to use and whether it was picked automatically
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
    pub id: String,
    pub auto: bool,
}

#[derive(Debug)]
pub struct OpenRouterClient {
    api_key: Secret,
    base_url: String,
    client: Client,
    retry: RetryPolicy,
    usage: Option<UsageGuard>,
}

impl OpenRouterClient {
    pub fn new(api_key: Secret, retry: RetryPolicy) -> Self {
        Self {
            api_key,
            base_url: OPENROUTER_BASE_URL.to_owned(),
            client: Client::new(),
            retry,
            usage: None,
        }
    }

    /// Counts every chat request and refuses new ones once the monthly cap is reached
    pub fn with_usage(mut self, usage: UsageGuard) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Points the client at another server, e.g. a test double
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        base_url.into().trim_end_matches('/').clone_into(&mut self.base_url);
        self
    }

    pub async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        let url = format!("{}/models", self.base_url);
        let response = send_with_retry(&self.retry, SERVICE, || self.client.get(&url))
            .await
            .map_err(reqwest::Error::without_url)
            .context("Failed to fetch the OpenRouter model list")?;
        let response = check_status(response).await?;
        let body: ModelsResponse =
            response.json().await.context("OpenRouter sent a model list that could not be read")?;
        Ok(body.data)
    }

    /// Sends OpenAI-format messages and returns the reply text. With a usage guard, fails with
    /// [`super::usage::CapReached`] instead of sending once the monthly cap is reached.
    pub async fn chat(
        &self,
        model: &str,
        messages: &[ChatMessage],
        max_tokens: u32,
    ) -> Result<String> {
        let month = current_month();
        if let Some(usage) = &self.usage {
            usage.check(&month)?;
        }
        let url = format!("{}/chat/completions", self.base_url);
        let body =
            serde_json::to_vec(&ChatRequest { model, messages, max_tokens, temperature: 0.2 })?;
        let auth = self.bearer()?;
        let response = send_with_retry(&self.retry, SERVICE, || {
            self.client
                .post(&url)
                .header(AUTHORIZATION, auth.clone())
                .header("HTTP-Referer", REFERER)
                .header("X-Title", TITLE)
                .header("Content-Type", "application/json")
                .body(body.clone())
        })
        .await
        .map_err(reqwest::Error::without_url)
        .context("Failed to reach OpenRouter")?;
        let response = check_status(response).await?;
        let reply: ChatResponse =
            response.json().await.context("OpenRouter sent a reply that could not be read")?;
        if let Some(usage) = &self.usage {
            let tokens = reply.usage.as_ref();
            let prompt = tokens.map_or(0, |t| t.prompt_tokens);
            let completion = tokens.map_or(0, |t| t.completion_tokens);
            if let Err(err) = usage.record(&month, model, prompt, completion) {
                tracing::warn!("{err:#}");
            }
        }
        reply
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message.content)
            .ok_or_else(|| anyhow!("OpenRouter's reply had no text"))
    }

    /// The pinned model, or the provider's cheapest one from the cached or fetched list,
    /// or the provider's fallback constant when the list cannot be fetched
    pub async fn resolve_model(
        &self,
        cache: &ModelCache,
        provider: &str,
        pinned: Option<&str>,
        now: i64,
    ) -> Result<ResolvedModel> {
        if let Some(id) = pinned {
            return Ok(ResolvedModel { id: id.to_owned(), auto: false });
        }
        let models = match cache.load_fresh(now) {
            Some(models) => Some(models),
            None => match self.list_models().await {
                Ok(models) => {
                    if let Err(err) = cache.save(&models, now) {
                        tracing::warn!("{err:#}");
                    }
                    Some(models)
                }
                Err(err) => {
                    tracing::warn!("{err:#}; using the fallback model");
                    None
                }
            },
        };
        let picked = models.as_deref().and_then(|models| cheapest_model(models, provider));
        let id = match picked {
            Some(model) => model.id.clone(),
            None => fallback_model(provider)
                .with_context(|| {
                    format!("No text chat model found for provider {provider:?} on OpenRouter")
                })?
                .to_owned(),
        };
        Ok(ResolvedModel { id, auto: true })
    }

    fn bearer(&self) -> Result<HeaderValue> {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.api_key.expose()))
            .map_err(|_| {
                anyhow!("llm.api_key contains characters not allowed in an HTTP header")
            })?;
        value.set_sensitive(true);
        Ok(value)
    }
}

/// Turns a non-success response into an error with the status and `OpenRouter`'s message
async fn check_status(response: Response) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let raw = response.text().await.unwrap_or_default();
    let detail = serde_json::from_str::<ErrorBody>(&raw)
        .map_or_else(|_| raw.trim().to_owned(), |body| body.error.message);
    bail!("OpenRouter returned HTTP {status}: {detail}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::llm::models::tests::sample_models;
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const KEY: &str = "sk-or-v1-secret-test-key";

    fn client(server: &MockServer) -> OpenRouterClient {
        let retry = RetryPolicy {
            max_retries: 1,
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
        };
        OpenRouterClient::new(Secret::new(KEY), retry).with_base_url(server.uri())
    }

    fn models_body() -> serde_json::Value {
        serde_json::json!({"data": sample_models()})
    }

    #[tokio::test]
    async fn test_list_models_parses_response() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body()))
            .mount(&server)
            .await;

        assert_eq!(client(&server).list_models().await.unwrap(), sample_models());
    }

    #[tokio::test]
    async fn test_resolve_fetches_saves_cache_and_picks_cheapest() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(models_body()))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cache = ModelCache::in_dir(dir.path());

        let resolved = client(&server).resolve_model(&cache, "openai", None, 10).await.unwrap();

        assert_eq!(resolved, ResolvedModel { id: "openai/gpt-nano".into(), auto: true });
        assert_eq!(cache.load_fresh(10), Some(sample_models()));
    }

    #[tokio::test]
    async fn test_resolve_uses_fresh_cache_without_network() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let cache = ModelCache::in_dir(dir.path());
        cache.save(&sample_models(), 10).unwrap();

        let resolved = client(&server).resolve_model(&cache, "anthropic", None, 20).await.unwrap();

        assert_eq!(resolved.id, "anthropic/claude-haiku");
    }

    #[tokio::test]
    async fn test_resolve_falls_back_when_list_fails() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(500)).mount(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let cache = ModelCache::in_dir(dir.path());

        let client = client(&server);
        let anthropic = client.resolve_model(&cache, "anthropic", None, 1).await.unwrap();
        let google = client.resolve_model(&cache, "google", None, 1).await;

        assert_eq!(
            anthropic,
            ResolvedModel { id: fallback_model("anthropic").unwrap().into(), auto: true }
        );
        assert!(google.unwrap_err().to_string().contains("No text chat model"));
        assert!(!cache.path().exists());
    }

    #[tokio::test]
    async fn test_resolve_keeps_pinned_model() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let cache = ModelCache::in_dir(dir.path());

        let resolved =
            client(&server).resolve_model(&cache, "openai", Some("openai/gpt-x"), 1).await.unwrap();

        assert_eq!(resolved, ResolvedModel { id: "openai/gpt-x".into(), auto: false });
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_chat_sends_openai_format_with_headers_and_reads_reply() {
        let server = MockServer::start().await;
        let expected_body = serde_json::json!({
            "model": "anthropic/claude-haiku",
            "messages": [{"role": "user", "content": "Reply with OK"}],
            "max_tokens": 5,
            "temperature": 0.2,
        });
        let reply =
            serde_json::json!({"choices": [{"message": {"role": "assistant", "content": "OK"}}]});
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .and(header("authorization", format!("Bearer {KEY}").as_str()))
            .and(header("http-referer", REFERER))
            .and(header("x-title", TITLE))
            .and(body_json(expected_body))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .expect(1)
            .mount(&server)
            .await;

        let text = client(&server)
            .chat("anthropic/claude-haiku", &[ChatMessage::user("Reply with OK")], 5)
            .await
            .unwrap();

        assert_eq!(text, "OK");
    }

    #[tokio::test]
    async fn test_chat_retries_429() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        let reply = serde_json::json!({"choices": [{"message": {"content": "OK"}}]});
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .mount(&server)
            .await;

        let text = client(&server).chat("m/x", &[ChatMessage::user("hi")], 5).await.unwrap();

        assert_eq!(text, "OK");
    }

    #[tokio::test]
    async fn test_chat_401_is_clear_and_never_contains_key() {
        let server = MockServer::start().await;
        let body =
            serde_json::json!({"error": {"code": 401, "message": "No auth credentials found"}});
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;

        let err = client(&server).chat("m/x", &[ChatMessage::user("hi")], 5).await.unwrap_err();

        let printed = format!("{err:#} {err:?}");
        assert!(
            printed.contains("401") && printed.contains("No auth credentials found"),
            "{printed}"
        );
        assert!(!printed.contains(KEY), "{printed}");
    }

    #[tokio::test]
    async fn test_chat_records_usage_then_refuses_at_cap_without_calling_openrouter() {
        use crate::llm::models::tests::model;
        use crate::llm::usage::{CapReached, UsageCap};

        let server = MockServer::start().await;
        let reply = serde_json::json!({
            "choices": [{"message": {"content": "OK"}}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 500, "total_tokens": 1500},
        });
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(reply))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let guard = UsageGuard::in_dir(dir.path(), Some(UsageCap::Euros(0.001)));
        guard.cache.save(&[model("m/x", "0.000001", "0.000002", 1)], 1).unwrap();
        let client = client(&server).with_usage(guard.clone());

        client.chat("m/x", &[ChatMessage::user("hi")], 5).await.unwrap();
        let err = client.chat("m/x", &[ChatMessage::user("hi")], 5).await.unwrap_err();

        let usage = guard.ledger.load(&current_month());
        assert_eq!(usage.requests, 1);
        assert!(usage.cost_eur > 0.001, "{usage:?}");
        assert_eq!(
            err.downcast_ref::<CapReached>(),
            Some(&CapReached { cap: UsageCap::Euros(0.001) })
        );
    }

    #[test]
    fn test_debug_never_prints_key() {
        let client = OpenRouterClient::new(
            Secret::new(KEY),
            RetryPolicy { max_retries: 0, base_delay: Duration::ZERO, max_delay: Duration::ZERO },
        );
        assert!(!format!("{client:?}").contains(KEY));
    }
}
