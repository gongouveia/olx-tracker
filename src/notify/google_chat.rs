//! Posts plain-text messages to a Google Chat space through its incoming webhook.

use anyhow::{Context, Result, bail};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};

use crate::api::RetryPolicy;
use crate::api::client::send_with_retry;
use crate::secret::Secret;

const HOST: &str = "chat.googleapis.com";
const CONTENT_TYPE_JSON: &str = "application/json; charset=UTF-8";
const SERVICE: &str = "Google Chat";

#[derive(Debug)]
pub struct GoogleChatWebhook {
    url: Secret,
    client: Client,
    retry: RetryPolicy,
}

#[derive(Serialize)]
struct Message<'a> {
    text: &'a str,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    message: String,
}

impl GoogleChatWebhook {
    pub fn new(url: Secret, retry: RetryPolicy) -> Self {
        Self { url, client: Client::new(), retry }
    }

    /// Posts one text message to the space
    pub async fn send(&self, text: &str) -> Result<()> {
        let body = serde_json::to_vec(&Message { text })?;
        let response = send_with_retry(&self.retry, SERVICE, || {
            self.client
                .post(self.url.expose())
                .header(CONTENT_TYPE, CONTENT_TYPE_JSON)
                .body(body.clone())
        })
        .await
        .map_err(reqwest::Error::without_url)
        .context("Failed to send the Google Chat message")?;

        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let raw = response.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<ErrorBody>(&raw)
            .map_or_else(|_| raw.trim().to_owned(), |body| body.error.message);
        bail!("Google Chat webhook returned HTTP {status}: {detail}")
    }
}

/// Checks that `raw` is a Google Chat incoming-webhook URL. Errors never quote the URL.
pub fn validate_webhook_url(raw: &str) -> Result<Secret> {
    let Ok(url) = Url::parse(raw) else {
        bail!("The Google Chat webhook URL is not a valid URL");
    };
    let segments: Vec<&str> = url.path_segments().map(Iterator::collect).unwrap_or_default();
    let path_ok = matches!(segments.as_slice(), ["v1", "spaces", id, "messages"] if !id.is_empty());
    if url.scheme() != "https" || url.host_str() != Some(HOST) || !path_ok {
        bail!(
            "The Google Chat webhook URL must look like \
             https://{HOST}/v1/spaces/<SPACE>/messages?key=…&token=…"
        );
    }
    let has = |name: &str| url.query_pairs().any(|(k, v)| k == name && !v.is_empty());
    if !has("key") || !has("token") {
        bail!("The Google Chat webhook URL needs both its key and token query parameters");
    }
    Ok(Secret::new(raw))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use wiremock::matchers::{body_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const VALID: &str = "https://chat.googleapis.com/v1/spaces/AAAA/messages?key=k1&token=t1";
    const MESSAGES_PATH: &str = "/v1/spaces/AAAA/messages";

    fn webhook(server: &MockServer) -> GoogleChatWebhook {
        let retry = RetryPolicy {
            max_retries: 2,
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
        };
        let url = format!("{}{MESSAGES_PATH}?key=k1&token=secret-token", server.uri());
        GoogleChatWebhook::new(Secret::new(url), retry)
    }

    #[tokio::test]
    async fn test_send_posts_text_payload_and_headers() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(MESSAGES_PATH))
            .and(query_param("token", "secret-token"))
            .and(header("content-type", CONTENT_TYPE_JSON))
            .and(body_json(serde_json::json!({"text": "olá"})))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;

        webhook(&server).send("olá").await.unwrap();
    }

    #[tokio::test]
    async fn test_send_retries_429_then_succeeds() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200)).mount(&server).await;

        webhook(&server).send("hi").await.unwrap();

        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_send_reports_status_and_message_without_url() {
        let server = MockServer::start().await;
        let body = serde_json::json!({"error": {"code": 400, "message": "Invalid JSON payload"}});
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(body))
            .expect(1)
            .mount(&server)
            .await;

        let err = webhook(&server).send("hi").await.unwrap_err();

        let printed = format!("{err:#}");
        assert!(printed.contains("400") && printed.contains("Invalid JSON payload"), "{printed}");
        assert!(!printed.contains("secret-token"), "{printed}");
    }

    #[tokio::test]
    async fn test_connection_error_does_not_leak_url() {
        let retry =
            RetryPolicy { max_retries: 0, base_delay: Duration::ZERO, max_delay: Duration::ZERO };
        let url = Secret::new("http://127.0.0.1:1/v1/spaces/A/messages?key=k&token=secret-token");

        let err = GoogleChatWebhook::new(url, retry).send("hi").await.unwrap_err();

        let printed = format!("{err:#}");
        assert!(!printed.contains("secret-token"), "{printed}");
    }

    #[test]
    fn test_validate_accepts_webhook_url() {
        assert_eq!(validate_webhook_url(VALID).unwrap().expose(), VALID);
    }

    #[test]
    fn test_validate_rejects_other_urls_without_quoting_them() {
        let bad = [
            "not a url token=leak",
            "http://chat.googleapis.com/v1/spaces/AAAA/messages?key=k&token=leak",
            "https://evil.example.com/v1/spaces/AAAA/messages?key=k&token=leak",
            "https://chat.googleapis.com/v1/spaces/AAAA?key=k&token=leak",
            "https://chat.googleapis.com/v1/spaces//messages?key=k&token=leak",
            "https://chat.googleapis.com/v1/spaces/AAAA/messages?token=leak",
            "https://chat.googleapis.com/v1/spaces/AAAA/messages?key=k&token=",
        ];
        for raw in bad {
            let err = validate_webhook_url(raw).unwrap_err().to_string();
            assert!(err.contains("Google Chat webhook URL"), "{raw}: {err}");
            assert!(!err.contains("leak"), "{raw}: {err}");
        }
    }
}
