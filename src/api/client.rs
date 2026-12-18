use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use reqwest::header::{
    ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER,
};
use reqwest::{Client, Proxy, RequestBuilder, Response, StatusCode};
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tracing::{debug, info, warn};

use crate::auth::{CredentialStore, jwt};
use crate::config::{ApiConfig, AuthConfig, Config};
use crate::secret::Secret;

use super::models::{LocationResponse, OfferData, SearchResponse};
use super::place::{Place, resolve_place};

/// Mask credentials in proxy URL for safe logging
fn mask_proxy_credentials(url: &str) -> String {
    // The last '@' ends the userinfo: a password may itself contain '@'.
    // Without a scheme everything before it is still credentials, so mask it too.
    let Some(at_pos) = url.rfind('@') else {
        return url.to_string();
    };
    let proto = url.find("://").map_or("", |end| &url[..end + 3]);
    format!("{proto}***:***@{}", &url[at_pos + 1..])
}

/// `Authorization: Bearer` value marked sensitive, so reqwest and hyper redact it in `Debug`.
/// The error names the setting, never the value.
fn bearer_header(token: &Secret) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
        anyhow::anyhow!("auth.bearer_token contains characters not allowed in an HTTP header")
    })?;
    value.set_sensitive(true);
    Ok(value)
}

/// The token from config.toml, else the one `set olx.access_token` or `login` stored.
/// Read each time a client is built, so a running daemon picks up a new token by itself.
fn configured_token(auth: &AuthConfig) -> Option<Secret> {
    if let Some(token) = &auth.bearer_token {
        return Some(token.clone());
    }
    let path = auth.credentials_path.as_ref()?;
    CredentialStore::new(path).access_token().unwrap_or_else(|error| {
        warn!("Ignoring the stored OLX token: {error:#}");
        None
    })
}

/// The bearer header, dropped once the token has expired: search is public, and an expired
/// token would turn every request into a 401
#[derive(Debug)]
struct BearerToken {
    header: HeaderValue,
    expires_at: Option<DateTime<Utc>>,
    expiry_reported: AtomicBool,
}

impl BearerToken {
    fn new(token: &Secret) -> Result<Self> {
        Ok(Self {
            header: bearer_header(token)?,
            expires_at: jwt::expires_at(token.expose()),
            expiry_reported: AtomicBool::new(false),
        })
    }

    fn header_at(&self, now: DateTime<Utc>) -> Option<HeaderValue> {
        match self.expires_at {
            Some(expired_at) if now >= expired_at => {
                if !self.expiry_reported.swap(true, Ordering::Relaxed) {
                    warn!(
                        "The OLX access token expired at {expired_at}; searching without it. \
                         Get a new one with `olx-tracker login` or `olx-tracker set olx.access_token`"
                    );
                }
                None
            }
            _ => Some(self.header.clone()),
        }
    }
}

/// How transient request failures are retried
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after the first attempt (0 disables retrying)
    pub max_retries: u32,
    /// Backoff ceiling before the first retry; doubles on each further retry
    pub base_delay: Duration,
    /// Upper bound for any single wait, including a server's `Retry-After`
    pub max_delay: Duration,
}

impl RetryPolicy {
    pub const fn from_config(api: &ApiConfig) -> Self {
        Self {
            max_retries: api.max_retries,
            base_delay: Duration::from_millis(api.retry_base_delay_ms),
            max_delay: Duration::from_millis(api.retry_max_delay_ms),
        }
    }

    /// Longest backoff before retry number `retry` (1-based), before jitter
    pub fn backoff_ceiling(&self, retry: u32) -> Duration {
        let factor = 2u32.saturating_pow(retry.saturating_sub(1));
        self.base_delay.saturating_mul(factor).min(self.max_delay)
    }

    /// Wait before retry number `retry`. A server's `Retry-After` wins over the backoff;
    /// otherwise the backoff ceiling is scaled by `jitter` (0.0..=1.0, "full jitter")
    pub fn delay_for(&self, retry: u32, retry_after: Option<Duration>, jitter: f64) -> Duration {
        retry_after.map_or_else(
            || self.backoff_ceiling(retry).mul_f64(jitter.clamp(0.0, 1.0)),
            |wait| wait.min(self.max_delay),
        )
    }
}

/// Whether a request outcome is worth another attempt
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    Done,
    Retry { retry_after: Option<Duration> },
}

const fn is_retryable_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
}

fn is_retryable_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request()
}

/// Parses a `Retry-After` header given in seconds; the HTTP-date form falls back to backoff
fn parse_retry_after(value: Option<&HeaderValue>) -> Option<Duration> {
    value?.to_str().ok()?.trim().parse::<u64>().ok().map(Duration::from_secs)
}

fn classify(outcome: &reqwest::Result<Response>) -> Attempt {
    match outcome {
        Ok(response) if is_retryable_status(response.status()) => {
            Attempt::Retry { retry_after: parse_retry_after(response.headers().get(RETRY_AFTER)) }
        }
        Err(err) if is_retryable_error(err) => Attempt::Retry { retry_after: None },
        _ => Attempt::Done,
    }
}

/// Names the failure without the request URL, which may carry a credential
fn describe(outcome: &reqwest::Result<Response>) -> String {
    match outcome {
        Ok(response) => format!("HTTP {}", response.status()),
        Err(err) if err.is_timeout() => "timed out".to_owned(),
        Err(err) if err.is_connect() => "connection failed".to_owned(),
        Err(_) => "request failed".to_owned(),
    }
}

/// Sends a request, retrying timeouts, connection errors and transient HTTP statuses.
///
/// Returns the last outcome once retries run out, so callers report it as before.
/// `service` names the target in the retry warnings, which never include the URL.
pub async fn send_with_retry<F>(
    policy: &RetryPolicy,
    service: &str,
    build: F,
) -> reqwest::Result<Response>
where
    F: Fn() -> RequestBuilder,
{
    let mut retry = 0;
    loop {
        let outcome = build().send().await;
        let Attempt::Retry { retry_after } = classify(&outcome) else {
            return outcome;
        };
        if retry >= policy.max_retries {
            return outcome;
        }
        retry += 1;
        let delay = policy.delay_for(retry, retry_after, fastrand::f64());
        warn!(
            "{service} request failed ({}); retry {retry}/{} in {delay:?}",
            describe(&outcome),
            policy.max_retries,
        );
        tokio::time::sleep(delay).await;
    }
}

/// Sort order for search results
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortOrder {
    /// Most recent first (default)
    #[default]
    Newest,
    /// Cheapest first
    PriceAsc,
    /// Most expensive first
    PriceDesc,
    /// Most relevant first
    Relevance,
}

impl SortOrder {
    /// Returns the OLX API parameter value
    pub const fn as_api_param(self) -> &'static str {
        match self {
            Self::Newest => "created_at:desc",
            Self::PriceAsc => "filter_float_price:asc",
            Self::PriceDesc => "filter_float_price:desc",
            Self::Relevance => "relevance:desc",
        }
    }
}

impl FromStr for SortOrder {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "newest" | "new" | "recent" => Ok(Self::Newest),
            "price_asc" | "price-asc" | "cheap" | "cheapest" => Ok(Self::PriceAsc),
            "price_desc" | "price-desc" | "expensive" => Ok(Self::PriceDesc),
            "relevance" | "relevant" => Ok(Self::Relevance),
            _ => Err(format!(
                "Unknown sort order: {s}. Valid: newest, cheapest, expensive, relevance"
            )),
        }
    }
}

/// Offset of the next page, or `None` when there is no next page.
///
/// Uses OLX's `links.next` when the response has links; without them (a replayed or test
/// response) it advances by the page's organic offers, the ones not listed as promoted.
fn next_offset(response: &SearchResponse, offset: i32) -> Option<i32> {
    if let Some(links) = &response.links {
        return links.next.as_ref().and_then(|link| offset_from_href(&link.href));
    }
    let promoted = response.metadata.source.as_ref().map_or(0, |source| source.promoted.len());
    let organic = response.data.len().saturating_sub(promoted);
    if organic == 0 {
        return None;
    }
    let next = offset.checked_add(i32::try_from(organic).ok()?)?;
    match response.metadata.total_elements {
        Some(total) if i64::from(next) >= total => None,
        _ => Some(next),
    }
}

fn offset_from_href(href: &str) -> Option<i32> {
    let url = reqwest::Url::parse(href).ok()?;
    url.query_pairs().find(|(key, _)| key == "offset").and_then(|(_, value)| value.parse().ok())
}

#[derive(Debug)]
pub struct OlxClient {
    client: Client,
    base_url: String,
    bearer: Option<BearerToken>,
    request_delay: Duration,
    retry: RetryPolicy,
}

#[derive(Debug, Clone)]
pub struct SearchParams {
    pub query: String,
    pub city_id: Option<i64>,
    pub region_id: Option<i64>,
    pub radius_km: Option<i32>,
    pub category_id: Option<i64>,
    /// Sent as `filter_float_price:from`
    pub min_price: Option<f64>,
    /// Sent as `filter_float_price:to`
    pub max_price: Option<f64>,
    pub sort: SortOrder,
    pub offset: i32,
    pub limit: i32,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            city_id: None,
            region_id: None,
            radius_km: None,
            category_id: None,
            min_price: None,
            max_price: None,
            sort: SortOrder::default(),
            offset: 0,
            limit: 50,
        }
    }
}

impl SearchParams {
    /// Points the search at `place`; OLX only applies `distance` around a city
    pub fn located(self, place: Option<Place>, radius_km: Option<i32>) -> Self {
        let around_city = matches!(place, Some(Place::City(_)));
        if radius_km.is_some() && !around_city {
            warn!("--radius needs a city, not a district: searching without it");
        }
        Self {
            city_id: place.and_then(Place::city_id),
            region_id: place.and_then(Place::region_id),
            radius_km: radius_km.filter(|_| around_city),
            ..self
        }
    }
}

impl OlxClient {
    pub fn new(config: &Config) -> Result<Self> {
        let user_agent = &config.api.user_agent;

        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("pt-PT,pt;q=0.9,en;q=0.8"));

        // OLX's CDN answers 403 to rustls over HTTP/2 but serves the same request over
        // HTTP/1.1, which costs nothing noticeable at one request per page (#33)
        let mut client_builder = Client::builder()
            .user_agent(user_agent)
            .default_headers(headers)
            .http1_only()
            .timeout(Duration::from_secs(30))
            .gzip(true)
            .brotli(true);

        if config.proxy.enabled {
            if let Some(proxy_url) = &config.proxy.url {
                let proxy = Proxy::all(proxy_url).with_context(|| {
                    format!("Invalid proxy URL: {}", mask_proxy_credentials(proxy_url))
                })?;
                client_builder = client_builder.proxy(proxy);
                info!("Using proxy: {}", mask_proxy_credentials(proxy_url));
            }
        }

        let client = client_builder.build()?;

        debug!("HTTP client initialized with user agent: {}", user_agent);

        Ok(Self {
            client,
            base_url: config.api.get_base_url().to_string(),
            bearer: configured_token(&config.auth).as_ref().map(BearerToken::new).transpose()?,
            request_delay: Duration::from_millis(config.api.request_delay_ms),
            retry: RetryPolicy::from_config(&config.api),
        })
    }

    async fn send_with_retry<F>(&self, build: F) -> reqwest::Result<Response>
    where
        F: Fn() -> RequestBuilder,
    {
        send_with_retry(&self.retry, "OLX", build).await
    }

    /// Resolves a place name through OLX's autocomplete; fails with `CityNotFound` if none match
    pub async fn lookup_city(&self, city_name: &str) -> Result<Place> {
        let base = self.base_url.replace("/api/v1/offers", "").replace("/api/v1/offer", "");
        let url = format!(
            "{}/api/v1/geo-encoder/location-autocomplete/?query={}",
            base,
            urlencoding::encode(city_name)
        );

        debug!("Looking up city: {}", url);

        let response = self
            .send_with_retry(|| self.client.get(&url))
            .await
            .context("Failed to lookup city")?;

        let status = response.status();
        if !status.is_success() {
            let body =
                response.text().await.unwrap_or_else(|e| format!("<failed to read body: {e}>"));
            anyhow::bail!("City lookup failed with status {status}: {body}");
        }

        let result: LocationResponse =
            response.json().await.context("Failed to parse location response")?;

        Ok(resolve_place(city_name, &result.data)?)
    }

    pub async fn search(&self, params: &SearchParams) -> Result<SearchResponse> {
        let mut url = format!("{}?query={}", self.base_url, urlencoding::encode(&params.query));

        url.push_str(&format!("&offset={}&limit={}", params.offset, params.limit));
        url.push_str(&format!("&sort_by={}", params.sort.as_api_param()));

        if let Some(city_id) = params.city_id {
            url.push_str(&format!("&city_id={city_id}"));
        }

        if let Some(region_id) = params.region_id {
            url.push_str(&format!("&region_id={region_id}"));
        }

        if let Some(radius) = params.radius_km {
            url.push_str(&format!("&distance={radius}"));
        }

        if let Some(category) = params.category_id {
            url.push_str(&format!("&category_id={category}"));
        }

        if let Some(min) = params.min_price {
            url.push_str(&format!("&filter_float_price:from={min}"));
        }

        if let Some(max) = params.max_price {
            url.push_str(&format!("&filter_float_price:to={max}"));
        }

        debug!("Searching OLX: {}", url);

        let build_request = || {
            let request = self.client.get(&url);
            // Add bearer token only if provided (OLX search is public)
            match self.bearer.as_ref().and_then(|bearer| bearer.header_at(Utc::now())) {
                Some(value) => request.header(AUTHORIZATION, value),
                None => request,
            }
        };

        let response =
            self.send_with_retry(build_request).await.context("Failed to send search request")?;

        let status = response.status();
        if !status.is_success() {
            let body =
                response.text().await.unwrap_or_else(|e| format!("<failed to read body: {e}>"));
            anyhow::bail!("API request failed with status {status}: {body}");
        }

        let result: SearchResponse =
            response.json().await.context("Failed to parse search response")?;

        debug!(
            "Found {} listings (total: {:?})",
            result.data.len(),
            result.metadata.total_elements
        );

        Ok(result)
    }

    /// Fetches pages until `max_results` unique offers are collected or OLX has no more.
    ///
    /// The next offset comes from OLX's `links.next`: a page holds about 50 organic offers plus
    /// promoted ones, and OLX advances by the organic count, so neither the page length nor
    /// `limit` gives the right offset (#34). Offers are deduplicated by id, because promoted
    /// offers also show up in their organic position on another page.
    pub async fn search_all(
        &self,
        params: &SearchParams,
        max_results: i32,
    ) -> Result<Vec<OfferData>> {
        let max_results = usize::try_from(max_results).unwrap_or(0);
        let mut all_results = Vec::new();
        let mut seen = HashSet::new();
        let mut offset = 0;
        let limit = params.limit.min(50);

        loop {
            let search_params = SearchParams { offset, limit, ..params.clone() };
            let response = self.search(&search_params).await?;
            let next = next_offset(&response, offset);

            let before = all_results.len();
            for offer in response.data {
                if seen.insert(offer.id) {
                    all_results.push(offer);
                }
            }
            let added = all_results.len() - before;

            let Some(next) = next else { break };
            if added == 0 || all_results.len() >= max_results || next <= offset {
                break;
            }
            offset = next;

            tokio::time::sleep(self.request_delay).await;
        }

        all_results.truncate(max_results);
        Ok(all_results)
    }

    pub const fn request_delay(&self) -> Duration {
        self.request_delay
    }
}

/// Trait for search client operations, enabling testing via mocking
#[async_trait::async_trait]
pub trait SearchClient {
    async fn lookup_city(&self, city_name: &str) -> Result<Place>;
    async fn search_all(&self, params: &SearchParams, max_results: i32) -> Result<Vec<OfferData>>;
    fn request_delay(&self) -> Duration;
}

#[async_trait::async_trait]
impl SearchClient for OlxClient {
    async fn lookup_city(&self, city_name: &str) -> Result<Place> {
        self.lookup_city(city_name).await
    }

    async fn search_all(&self, params: &SearchParams, max_results: i32) -> Result<Vec<OfferData>> {
        self.search_all(params, max_results).await
    }

    fn request_delay(&self) -> Duration {
        self.request_delay()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::place::CityNotFound;
    use crate::config::{
        ApiConfig, AuthConfig, DatabaseConfig, DealConfig, NotificationConfig, OlxCountry,
        ProxyConfig,
    };
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn make_retry_client(server: &MockServer, max_retries: u32) -> OlxClient {
        let mut config = make_test_config(server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", server.uri()));
        config.api.max_retries = max_retries;
        OlxClient::new(&config).unwrap()
    }

    fn one_offer_body() -> serde_json::Value {
        serde_json::json!({
            "data": [{"id": 1, "title": "Item", "url": "https://test.com/1", "params": []}],
            "metadata": {"total_elements": 1}
        })
    }

    async fn mount_once(server: &MockServer, template: ResponseTemplate) {
        Mock::given(method("GET"))
            .respond_with(template)
            .up_to_n_times(1)
            .with_priority(1)
            .mount(server)
            .await;
    }

    async fn mount_always(server: &MockServer, template: ResponseTemplate) {
        Mock::given(method("GET")).respond_with(template).mount(server).await;
    }

    async fn request_count(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().len()
    }

    fn search_params() -> SearchParams {
        SearchParams { query: "test".to_string(), ..Default::default() }
    }

    fn make_test_config(base_url: String) -> Config {
        Config {
            auth: AuthConfig { bearer_token: Some("test_token".into()), credentials_path: None },
            api: ApiConfig {
                user_agent: "Mozilla/5.0 Test".to_string(),
                country: OlxCountry::Pt,
                request_delay_ms: 0,
                base_url: Some(base_url),
                max_retries: 3,
                retry_base_delay_ms: 1,
                retry_max_delay_ms: 5,
            },
            proxy: ProxyConfig { enabled: false, url: None },
            deals: DealConfig::default(),
            database: DatabaseConfig::default(),
            notifications: NotificationConfig::default(),
        }
    }

    #[test]
    fn test_search_params_default() {
        let params = SearchParams::default();
        assert_eq!(params.offset, 0);
        assert_eq!(params.limit, 50);
    }

    #[tokio::test]
    async fn test_olx_client_new() {
        let config = make_test_config("https://www.olx.pt".to_string());
        let client = OlxClient::new(&config);
        assert!(client.is_ok());
    }

    #[tokio::test]
    async fn test_search_success() {
        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "data": [{
                "id": 123_456_789,
                "title": "Test Listing",
                "url": "https://www.olx.pt/d/test",
                "params": []
            }],
            "metadata": {
                "total_elements": 1
            }
        });

        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let params = SearchParams { query: "test".to_string(), ..Default::default() };

        let result = client.search(&params).await;
        assert!(result.is_ok());
        let search_result = result.unwrap();
        assert_eq!(search_result.data.len(), 1);
        assert_eq!(search_result.data[0].title, "Test Listing");
    }

    #[tokio::test]
    async fn test_lookup_city_success() {
        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "data": [{
                "id": 123,
                "city": {
                    "id": 123,
                    "name": "Lisboa"
                },
                "region": null,
                "municipality": null
            }]
        });

        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let place = client.lookup_city("lisboa").await.unwrap();
        assert_eq!(place, Place::City(123));
    }

    #[tokio::test]
    async fn test_lookup_city_not_found() {
        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "data": []
        });

        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let err = client.lookup_city("nonexistent").await.unwrap_err();
        assert_eq!(
            err.downcast_ref::<CityNotFound>(),
            Some(&CityNotFound { name: "nonexistent".to_string(), suggestions: Vec::new() })
        );
    }

    #[tokio::test]
    async fn test_search_all_pagination() {
        let mock_server = MockServer::start().await;

        // Mock response that returns empty data (simulates no results)
        let response_body = serde_json::json!({
            "data": [],
            "metadata": {"total_elements": 0}
        });

        // Mock accepts any GET request
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let params = SearchParams { query: "test".to_string(), limit: 2, ..Default::default() };

        // search_all should work with no results
        let result = client.search_all(&params, 10).await;
        assert!(result.is_ok());
        let offers = result.unwrap();
        assert_eq!(offers.len(), 0);
    }

    #[tokio::test]
    async fn test_search_error_handling() {
        let mock_server = MockServer::start().await;

        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let params = SearchParams { query: "test".to_string(), ..Default::default() };

        let result = client.search(&params).await;
        assert!(result.is_err());
    }

    #[test]
    fn test_mask_proxy_credentials_with_auth() {
        let url = "socks5://user:password@proxy.example.com:1080";
        let masked = mask_proxy_credentials(url);
        assert_eq!(masked, "socks5://***:***@proxy.example.com:1080");
    }

    #[test]
    fn test_mask_proxy_credentials_http_with_auth() {
        let url = "http://admin:secret123@10.0.0.1:8080";
        let masked = mask_proxy_credentials(url);
        assert_eq!(masked, "http://***:***@10.0.0.1:8080");
    }

    #[test]
    fn test_mask_proxy_credentials_https_with_auth() {
        let url = "https://myuser:mypass@proxy.corp.net:3128/path";
        let masked = mask_proxy_credentials(url);
        assert_eq!(masked, "https://***:***@proxy.corp.net:3128/path");
    }

    #[test]
    fn test_mask_proxy_credentials_no_auth() {
        let url = "socks5://proxy.example.com:1080";
        let masked = mask_proxy_credentials(url);
        assert_eq!(masked, url);
    }

    #[test]
    fn test_mask_proxy_credentials_no_protocol() {
        let masked = mask_proxy_credentials("user:pass@host:port");
        assert_eq!(masked, "***:***@host:port");
    }

    #[test]
    fn test_mask_proxy_credentials_password_with_at_sign() {
        let masked = mask_proxy_credentials("socks5://user:p@ss@proxy.example.com:1080");
        assert_eq!(masked, "socks5://***:***@proxy.example.com:1080");
    }

    #[test]
    fn test_client_debug_does_not_print_bearer_token() {
        let mut config = make_test_config("http://localhost".to_string());
        config.auth.bearer_token = Some("eyJ-very-secret-token".into());

        let printed = format!("{:?}", OlxClient::new(&config).unwrap());

        assert!(!printed.contains("very-secret"), "{printed}");
    }

    #[test]
    fn test_client_debug_does_not_print_proxy_password() {
        let mut config = make_test_config("http://localhost".to_string());
        config.proxy = ProxyConfig {
            enabled: true,
            url: Some("socks5://user:hunter2-proxy-pass@127.0.0.1:1080".to_string()),
        };

        let printed = format!("{:?}", OlxClient::new(&config).unwrap());

        assert!(!printed.contains("hunter2-proxy-pass"), "{printed}");
    }

    #[test]
    fn test_invalid_bearer_token_error_does_not_print_it() {
        let mut config = make_test_config("http://localhost".to_string());
        config.auth.bearer_token = Some("very-secret\nvalue".into());

        let err = OlxClient::new(&config).unwrap_err();

        let printed = format!("{err:?}");
        assert!(printed.contains("auth.bearer_token"), "{printed}");
        assert!(!printed.contains("very-secret"), "{printed}");
    }

    #[test]
    fn test_mask_proxy_credentials_empty() {
        let url = "";
        let masked = mask_proxy_credentials(url);
        assert_eq!(masked, url);
    }

    #[test]
    fn test_sort_order_from_str() {
        assert!(matches!(SortOrder::from_str("newest"), Ok(SortOrder::Newest)));
        assert!(matches!(SortOrder::from_str("cheapest"), Ok(SortOrder::PriceAsc)));
        assert!(matches!(SortOrder::from_str("expensive"), Ok(SortOrder::PriceDesc)));
        assert!(matches!(SortOrder::from_str("relevance"), Ok(SortOrder::Relevance)));
        assert!(SortOrder::from_str("invalid").is_err());
    }

    #[test]
    fn test_sort_order_as_api_param() {
        assert_eq!(SortOrder::Newest.as_api_param(), "created_at:desc");
        assert_eq!(SortOrder::PriceAsc.as_api_param(), "filter_float_price:asc");
        assert_eq!(SortOrder::PriceDesc.as_api_param(), "filter_float_price:desc");
        assert_eq!(SortOrder::Relevance.as_api_param(), "relevance:desc");
    }

    #[tokio::test]
    async fn test_requests_send_the_configured_user_agent() {
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"data": []})))
            .mount(&mock_server)
            .await;
        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        config.api.user_agent = "olx-tracker/test".to_string();
        let client = OlxClient::new(&config).unwrap();

        client.search(&search_params()).await.unwrap();

        let requests = mock_server.received_requests().await.unwrap();
        assert_eq!(requests[0].headers.get("user-agent").unwrap(), "olx-tracker/test");
    }

    /// The autocomplete for "Porto" has no city named Porto, only places in district 13
    fn porto_autocomplete() -> serde_json::Value {
        serde_json::json!({
            "data": [
                {"city": {"id": 33_555_456, "name": "Porto Santo"},
                 "region": {"id": 32, "name": "Ilha de Porto Santo"}},
                {"city": {"id": 13_635_592, "name": "Rio Tinto"},
                 "region": {"id": 13, "name": "Porto"}}
            ]
        })
    }

    async fn autocomplete_client(server: &MockServer, body: serde_json::Value) -> OlxClient {
        Mock::given(method("GET"))
            .and(path("/api/v1/geo-encoder/location-autocomplete/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
        make_retry_client(server, 0)
    }

    async fn sent_search_query(server: &MockServer, params: &SearchParams) -> String {
        Mock::given(method("GET"))
            .and(path("/api/v1/offers"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": [], "metadata": {}})),
            )
            .mount(server)
            .await;
        make_retry_client(server, 0).search(params).await.unwrap();
        let requests = server.received_requests().await.unwrap();
        requests.last().unwrap().url.query().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn test_lookup_city_district_sends_region_id() {
        let server = MockServer::start().await;
        let client = autocomplete_client(&server, porto_autocomplete()).await;

        let place = client.lookup_city("Porto").await.unwrap();
        let query =
            sent_search_query(&server, &search_params().located(Some(place), Some(10))).await;

        assert_eq!(place, Place::Region(13));
        assert!(query.contains("region_id=13"), "{query}");
        assert!(!query.contains("city_id") && !query.contains("distance"), "{query}");
    }

    #[tokio::test]
    async fn test_lookup_city_exact_city_sends_city_id_and_distance() {
        let server = MockServer::start().await;
        let client = autocomplete_client(&server, porto_autocomplete()).await;

        let place = client.lookup_city("rio tinto").await.unwrap();
        let query =
            sent_search_query(&server, &search_params().located(Some(place), Some(10))).await;

        assert_eq!(place, Place::City(13_635_592));
        assert!(query.contains("city_id=13635592") && query.contains("distance=10"), "{query}");
        assert!(!query.contains("region_id"), "{query}");
    }

    #[tokio::test]
    async fn test_lookup_city_unmatched_name_lists_suggestions() {
        let server = MockServer::start().await;
        let client = autocomplete_client(&server, porto_autocomplete()).await;

        let err = client.lookup_city("Port").await.unwrap_err();

        assert_eq!(
            err.to_string(),
            "City not found: Port. Did you mean: Porto Santo, Ilha de Porto Santo, Rio Tinto, Porto?"
        );
    }

    #[tokio::test]
    async fn test_search_without_place_sends_no_location() {
        let server = MockServer::start().await;
        let query = sent_search_query(&server, &search_params().located(None, Some(10))).await;
        assert!(
            !query.contains("city_id")
                && !query.contains("region_id")
                && !query.contains("distance"),
            "{query}"
        );
    }

    #[tokio::test]
    async fn test_search_with_city_and_radius() {
        let mock_server = MockServer::start().await;

        let response_body = serde_json::json!({
            "data": [{
                "id": 123,
                "title": "Test Item",
                "url": "https://test.com/item",
                "params": []
            }],
            "metadata": {"total_elements": 1}
        });

        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(&response_body))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        let params = SearchParams {
            query: "test".to_string(),
            city_id: Some(123),
            radius_km: Some(50),
            category_id: Some(456),
            ..Default::default()
        };

        let result = client.search(&params).await;
        assert!(result.is_ok());
    }

    async fn price_range_query(min_price: Option<f64>, max_price: Option<f64>) -> String {
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [],
                "metadata": {}
            })))
            .mount(&mock_server)
            .await;
        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();
        let params = SearchParams { min_price, max_price, ..search_params() };
        client.search(&params).await.unwrap();
        let requests = mock_server.received_requests().await.unwrap();
        requests[0].url.query().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn test_search_sends_price_range() {
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/offers"))
            .and(query_param("filter_float_price:from", "300"))
            .and(query_param("filter_float_price:to", "400.5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [],
                "metadata": {}
            })))
            .expect(1)
            .mount(&mock_server)
            .await;
        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();
        let params =
            SearchParams { min_price: Some(300.0), max_price: Some(400.5), ..search_params() };
        assert!(client.search(&params).await.is_ok());
    }

    #[tokio::test]
    async fn test_search_sends_only_the_set_price_limit() {
        let min_only = price_range_query(Some(300.0), None).await;
        assert!(min_only.contains("filter_float_price:from=300"));
        assert!(!min_only.contains("filter_float_price:to"));

        let max_only = price_range_query(None, Some(400.0)).await;
        assert!(max_only.contains("filter_float_price:to=400"));
        assert!(!max_only.contains("filter_float_price:from"));
    }

    #[tokio::test]
    async fn test_search_without_price_range_sends_no_price_params() {
        let query = price_range_query(None, None).await;
        assert!(!query.contains("filter_float_price:from"), "{query}");
        assert!(!query.contains("filter_float_price:to"), "{query}");
    }

    #[tokio::test]
    async fn test_search_all_keeps_price_range_on_every_page() {
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("filter_float_price:from", "100"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{"id": 1, "title": "A", "url": "https://www.olx.pt/d/a", "params": []}],
                "metadata": {}
            })))
            .expect(2)
            .mount(&mock_server)
            .await;
        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();
        let params = SearchParams { min_price: Some(100.0), ..search_params() };
        let offers = client.search_all(&params, 2).await.unwrap();
        // Both pages return the same offer: it is kept once, and paging stops there
        assert_eq!(offers.len(), 1);
    }

    #[tokio::test]
    async fn test_lookup_city_error_handling() {
        let mock_server = MockServer::start().await;

        // Mock returns 500 error
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
            .mount(&mock_server)
            .await;

        let mut config = make_test_config(mock_server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", mock_server.uri()));
        let client = OlxClient::new(&config).unwrap();

        // Should fail with error
        let result = client.lookup_city("test").await;
        assert!(result.is_err());
    }

    #[test]
    fn test_request_delay() {
        let mut config = make_test_config("http://test.com".to_string());
        config.api.request_delay_ms = 1500;
        let client = OlxClient::new(&config).unwrap();

        let delay = client.request_delay();
        assert_eq!(delay.as_millis(), 1500);
    }

    #[test]
    fn test_backoff_ceiling_doubles_then_caps() {
        let policy = RetryPolicy {
            max_retries: 6,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(1000),
        };
        let ceilings: Vec<u128> = (1..=6).map(|r| policy.backoff_ceiling(r).as_millis()).collect();
        assert_eq!(ceilings, vec![100, 200, 400, 800, 1000, 1000]);
    }

    #[test]
    fn test_backoff_ceiling_does_not_overflow() {
        let policy = RetryPolicy {
            max_retries: u32::MAX,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
        };
        assert_eq!(policy.backoff_ceiling(u32::MAX), Duration::from_secs(30));
    }

    #[test]
    fn test_delay_for_applies_full_jitter() {
        let policy = RetryPolicy {
            max_retries: 3,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(1000),
        };
        assert_eq!(policy.delay_for(3, None, 0.0), Duration::ZERO);
        assert_eq!(policy.delay_for(3, None, 0.5), Duration::from_millis(200));
        assert_eq!(policy.delay_for(3, None, 1.0), Duration::from_millis(400));
        assert_eq!(policy.delay_for(3, None, 7.0), Duration::from_millis(400));
    }

    #[test]
    fn test_delay_for_prefers_retry_after_capped_at_max() {
        let policy = RetryPolicy {
            max_retries: 3,
            base_delay: Duration::from_millis(100),
            max_delay: Duration::from_millis(1000),
        };
        let short = Some(Duration::from_millis(300));
        assert_eq!(policy.delay_for(1, short, 0.0), Duration::from_millis(300));
        let long = Some(Duration::from_secs(120));
        assert_eq!(policy.delay_for(1, long, 0.0), Duration::from_millis(1000));
    }

    #[test]
    fn test_retry_policy_from_config() {
        let config = make_test_config("http://test.com".to_string());
        let policy = RetryPolicy::from_config(&config.api);
        assert_eq!(
            policy,
            RetryPolicy {
                max_retries: 3,
                base_delay: Duration::from_millis(1),
                max_delay: Duration::from_millis(5),
            }
        );
    }

    #[test]
    fn test_parse_retry_after() {
        let seconds = HeaderValue::from_static("7");
        assert_eq!(parse_retry_after(Some(&seconds)), Some(Duration::from_secs(7)));
        let padded = HeaderValue::from_static(" 2 ");
        assert_eq!(parse_retry_after(Some(&padded)), Some(Duration::from_secs(2)));
        let date = HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT");
        assert_eq!(parse_retry_after(Some(&date)), None);
        assert_eq!(parse_retry_after(None), None);
    }

    #[test]
    fn test_retryable_statuses() {
        let retryable: Vec<u16> = [200, 400, 401, 403, 404, 408, 429, 500, 501, 502, 503, 504]
            .into_iter()
            .filter(|code| is_retryable_status(StatusCode::from_u16(*code).unwrap()))
            .collect();
        assert_eq!(retryable, vec![408, 429, 500, 502, 503, 504]);
    }

    #[tokio::test]
    async fn test_connection_refused_is_retryable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let err = reqwest::get(format!("http://{addr}/")).await.unwrap_err();
        assert!(is_retryable_error(&err), "expected a retryable error, got {err:?}");
    }

    #[tokio::test]
    async fn test_search_retries_transient_status_then_succeeds() {
        let server = MockServer::start().await;
        mount_once(&server, ResponseTemplate::new(503)).await;
        mount_always(&server, ResponseTemplate::new(200).set_body_json(one_offer_body())).await;

        let result = make_retry_client(&server, 3).search(&search_params()).await;

        assert_eq!(result.unwrap().data.len(), 1);
        assert_eq!(request_count(&server).await, 2);
    }

    #[tokio::test]
    async fn test_search_honours_retry_after_on_429() {
        let server = MockServer::start().await;
        // Retry-After asks for 1s; the 5ms retry_max_delay cap keeps the test fast
        mount_once(&server, ResponseTemplate::new(429).insert_header("Retry-After", "1")).await;
        mount_always(&server, ResponseTemplate::new(200).set_body_json(one_offer_body())).await;

        let started = std::time::Instant::now();
        let result = make_retry_client(&server, 3).search(&search_params()).await;

        assert!(result.is_ok());
        assert_eq!(request_count(&server).await, 2);
        assert!(started.elapsed() < Duration::from_millis(900));
    }

    #[tokio::test]
    async fn test_search_does_not_retry_client_errors() {
        let server = MockServer::start().await;
        mount_always(&server, ResponseTemplate::new(404)).await;

        let result = make_retry_client(&server, 3).search(&search_params()).await;

        assert!(result.unwrap_err().to_string().contains("404"));
        assert_eq!(request_count(&server).await, 1);
    }

    #[tokio::test]
    async fn test_search_gives_up_after_max_retries() {
        let server = MockServer::start().await;
        mount_always(&server, ResponseTemplate::new(503)).await;

        let result = make_retry_client(&server, 2).search(&search_params()).await;

        assert!(result.unwrap_err().to_string().contains("503"));
        assert_eq!(request_count(&server).await, 3);
    }

    #[tokio::test]
    async fn test_search_zero_retries_sends_once() {
        let server = MockServer::start().await;
        mount_always(&server, ResponseTemplate::new(503)).await;

        let result = make_retry_client(&server, 0).search(&search_params()).await;

        assert!(result.is_err());
        assert_eq!(request_count(&server).await, 1);
    }

    /// The Authorization header of the one search a client with this auth config sends
    async fn sent_authorization(auth: AuthConfig) -> Option<String> {
        let server = MockServer::start().await;
        mount_always(&server, ResponseTemplate::new(200).set_body_json(one_offer_body())).await;
        let mut config = make_test_config(server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", server.uri()));
        config.auth = auth;

        OlxClient::new(&config).unwrap().search(&search_params()).await.unwrap();

        let requests = server.received_requests().await.unwrap();
        requests[0].headers.get("authorization").map(|v| v.to_str().unwrap().to_string())
    }

    fn olx_jwt(expires: chrono::DateTime<Utc>) -> String {
        crate::auth::jwt::fake_token(&serde_json::json!({"exp": expires.timestamp()}))
    }

    #[tokio::test]
    async fn test_unexpired_token_is_sent() {
        let token = olx_jwt(Utc::now() + chrono::TimeDelta::minutes(20));
        let auth = AuthConfig { bearer_token: Some(token.as_str().into()), credentials_path: None };
        assert_eq!(sent_authorization(auth).await, Some(format!("Bearer {token}")));
    }

    #[tokio::test]
    async fn test_expired_token_is_not_sent() {
        let token = olx_jwt(Utc::now() - chrono::TimeDelta::minutes(1));
        let auth = AuthConfig { bearer_token: Some(token.into()), credentials_path: None };
        assert_eq!(sent_authorization(auth).await, None);
    }

    #[tokio::test]
    async fn test_stored_token_is_used_when_config_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::auth::CREDENTIALS_FILE);
        CredentialStore::new(&path).save_access_token(&Secret::new("stored")).unwrap();
        let auth = AuthConfig { bearer_token: None, credentials_path: Some(path) };
        assert_eq!(sent_authorization(auth).await, Some("Bearer stored".to_string()));
    }

    #[tokio::test]
    async fn test_config_token_wins_over_stored_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::auth::CREDENTIALS_FILE);
        CredentialStore::new(&path).save_access_token(&Secret::new("stored")).unwrap();
        let auth =
            AuthConfig { bearer_token: Some("explicit".into()), credentials_path: Some(path) };
        assert_eq!(sent_authorization(auth).await, Some("Bearer explicit".to_string()));
    }

    #[tokio::test]
    async fn test_unreadable_store_means_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(crate::auth::CREDENTIALS_FILE);
        std::fs::write(&path, "not toml [").unwrap();
        let auth = AuthConfig { bearer_token: None, credentials_path: Some(path) };
        assert_eq!(sent_authorization(auth).await, None);
    }

    #[tokio::test]
    async fn test_search_retries_keep_bearer_token() {
        let server = MockServer::start().await;
        mount_once(&server, ResponseTemplate::new(502)).await;
        mount_always(&server, ResponseTemplate::new(200).set_body_json(one_offer_body())).await;

        make_retry_client(&server, 3).search(&search_params()).await.unwrap();

        let auth: Vec<_> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|r| r.headers.get("authorization").map(|v| v.to_str().unwrap().to_string()))
            .collect();
        assert_eq!(auth, vec![Some("Bearer test_token".to_string()); 2]);
    }

    #[tokio::test]
    async fn test_lookup_city_retries_transient_status() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "data": [{"id": 1, "city": {"id": 13, "name": "Porto"}, "region": null, "municipality": null}]
        });
        mount_once(&server, ResponseTemplate::new(504)).await;
        Mock::given(method("GET"))
            .and(path("/api/v1/geo-encoder/location-autocomplete/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;

        let place = make_retry_client(&server, 3).lookup_city("Porto").await.unwrap();

        assert_eq!(place, Place::City(13));
        assert_eq!(request_count(&server).await, 2);
    }

    fn offers_json(ids: &[i64]) -> Vec<serde_json::Value> {
        ids.iter()
            .map(|id| {
                serde_json::json!({
                    "id": id, "title": format!("Offer {id}"),
                    "url": format!("https://www.olx.pt/d/{id}"), "params": []
                })
            })
            .collect()
    }

    /// A page as OLX returns it: promoted offers first, then organic ones, and `links.next`
    /// pointing at the next offset unless this is the last page
    fn olx_page(promoted: &[i64], organic: &[i64], next: Option<i32>) -> serde_json::Value {
        let mut data = offers_json(promoted);
        data.extend(offers_json(organic));
        let links = next.map_or_else(
            || serde_json::json!({}),
            |offset| {
                serde_json::json!({"next": {"href": format!(
                    "https://www.olx.pt/api/v1/offers?query=test&offset={offset}&limit=50"
                )}})
            },
        );
        serde_json::json!({
            "data": data,
            "metadata": {
                "total_elements": 1000,
                "source": {"promoted": (0..promoted.len()).collect::<Vec<_>>()}
            },
            "links": links
        })
    }

    async fn mount_page(server: &MockServer, offset: &str, body: serde_json::Value) {
        Mock::given(method("GET"))
            .and(query_param("offset", offset))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .expect(1)
            .mount(server)
            .await;
    }

    fn paging_client(server: &MockServer) -> OlxClient {
        let mut config = make_test_config(server.uri());
        config.api.base_url = Some(format!("{}/api/v1/offers", server.uri()));
        OlxClient::new(&config).unwrap()
    }

    fn ids(offers: &[OfferData]) -> Vec<i64> {
        offers.iter().map(|offer| offer.id).collect()
    }

    #[tokio::test]
    async fn test_search_all_follows_links_next_and_drops_duplicates() {
        let server = MockServer::start().await;
        // Page 1: 3 promoted + 50 organic; OLX says the next page starts at 50, not 53
        let page1_organic: Vec<i64> = (1..=50).collect();
        mount_page(&server, "0", olx_page(&[901, 902, 903], &page1_organic, Some(50))).await;
        // Page 2: promoted 901 again and organic 7 shown as promoted; 49 organic, next is 99
        let page2_organic: Vec<i64> = (51..=99).collect();
        mount_page(&server, "50", olx_page(&[901, 7], &page2_organic, Some(99))).await;
        // Last page: no next link
        mount_page(&server, "99", olx_page(&[], &[100, 101], None)).await;

        let offers = paging_client(&server).search_all(&search_params(), 500).await.unwrap();

        let mut expected = vec![901, 902, 903];
        expected.extend(1..=101);
        assert_eq!(ids(&offers), expected);
    }

    #[tokio::test]
    async fn test_search_all_counts_max_results_after_deduplication() {
        let server = MockServer::start().await;
        mount_page(&server, "0", olx_page(&[900], &[1, 2], Some(2))).await;
        mount_page(&server, "2", olx_page(&[900], &[1, 3, 4], Some(5))).await;

        let offers = paging_client(&server).search_all(&search_params(), 4).await.unwrap();

        assert_eq!(ids(&offers), vec![900, 1, 2, 3]);
    }

    #[tokio::test]
    async fn test_search_all_without_links_advances_by_organic_offers() {
        let server = MockServer::start().await;
        let page = |promoted: &[i64], organic: &[i64]| {
            let mut body = olx_page(promoted, organic, None);
            body.as_object_mut().unwrap().remove("links");
            body
        };
        mount_page(&server, "0", page(&[900], &[1, 2, 3])).await;
        mount_page(&server, "3", page(&[900], &[4, 5])).await;
        mount_page(&server, "5", page(&[], &[])).await;

        let offers = paging_client(&server).search_all(&search_params(), 50).await.unwrap();

        assert_eq!(ids(&offers), vec![900, 1, 2, 3, 4, 5]);
    }

    #[tokio::test]
    async fn test_search_all_without_links_stops_at_total_elements() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "data": offers_json(&[1, 2]),
            "metadata": {"total_elements": 2}
        });
        mount_page(&server, "0", body).await;

        let offers = paging_client(&server).search_all(&search_params(), 50).await.unwrap();

        assert_eq!(ids(&offers), vec![1, 2]);
    }

    #[test]
    fn test_offset_from_href() {
        assert_eq!(
            offset_from_href("https://www.olx.pt/api/v1/offers?query=ps5&offset=149&limit=50"),
            Some(149)
        );
        assert_eq!(offset_from_href("https://www.olx.pt/api/v1/offers?query=ps5"), None);
        assert_eq!(offset_from_href("not a url"), None);
    }
}
