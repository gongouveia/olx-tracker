use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
    response::Response,
};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;

use crate::campaign::{CampaignStatus, Intent};
use crate::config::Config;
use crate::db::{Database, NewCampaign};
use crate::outbox::MESSAGE_SPACING;
use crate::outbox::fake::FakeClock;
use crate::server::queue::SendQueue;
use crate::server::sender::fake::FakeSender;
use crate::server::{AppState, build_app};

const SECRET: &str = "secret-key";
const CLOSED_PORT_URL: &str = "http://127.0.0.1:9/api/v1/offers";
const CHECK_FAILED_NOTICE: &str =
    "/campaigns/1?notice=The%20OLX%20check%20failed.%20The%20server%20log%20has%20the%20details.";
const DRAFT_NOTICE: &str = "/campaigns/1?notice=Campaign%20saved%20as%20a%20draft.";
const COUNT_FAILED_TEXT: &str = "Could not count the listings on OLX right now.";
const SETTINGS_FILE: &str = "settings.toml";
const CREDENTIALS_FILE: &str = "credentials.toml";

struct Harness {
    dir: TempDir,
    state: AppState,
    sender: Arc<FakeSender>,
    /// Frozen: queued messages wait until a test moves it
    clock: Arc<FakeClock>,
}

impl Harness {
    fn new(api_key: Option<&str>) -> Self {
        Self::with_sender(api_key, FakeSender::default())
    }

    fn with_sender(api_key: Option<&str>, sender: FakeSender) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("olx.db").to_string_lossy().to_string();
        let mut config = Config::minimal();
        config.api.base_url = Some(CLOSED_PORT_URL.to_string());
        config.api.max_retries = 0;
        let sender = Arc::new(sender);
        let clock = Arc::new(FakeClock::frozen());
        let state = AppState {
            db_path,
            config,
            config_path: dir.path().join("config.toml"),
            api_key: api_key.map(Into::into),
            timeout: std::time::Duration::from_secs(5),
            daemon: Arc::new(tokio::sync::Mutex::new(None)),
            sender: sender.clone(),
            outbox: Arc::new(SendQueue::new(clock.clone())),
        };
        Self { dir, state, sender, clock }
    }

    fn db(&self) -> Database {
        Database::open(&self.state.db_path).unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    async fn get(&self, uri: &str, cookie: Option<&str>) -> Response {
        let mut builder = Request::builder().method("GET").uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        self.send(builder.body(Body::empty()).unwrap()).await
    }

    async fn post(&self, uri: &str, fields: &[(&str, &str)]) -> Response {
        self.post_with(uri, fields, &[]).await
    }

    async fn post_with(
        &self,
        uri: &str,
        fields: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Response {
        let mut builder = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        self.send(builder.body(Body::from(encode_form(fields))).unwrap()).await
    }

    async fn send(&self, request: Request<Body>) -> Response {
        let app: Router = build_app(self.state.clone());
        app.oneshot(request).await.unwrap()
    }

    fn seed_campaign(&self, status: CampaignStatus) -> i64 {
        let db = self.db();
        let search_id = db
            .create_search(
                "Xiaomi TV",
                "Xiaomi TV A2 55",
                None,
                Some(300.0),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        db.create_campaign(&NewCampaign {
            name: "Xiaomi TV".to_string(),
            product: "Xiaomi TV A2 55".to_string(),
            status,
            intent: Intent::Discount,
            ceiling: Some(300.0),
            place: Some("Coimbra".to_string()),
            search_id,
        })
        .unwrap()
    }

    /// A listing with a real-looking OLX ad link, which the sender accepts
    fn seed_ad(&self, id: i64) -> String {
        let url = format!("https://www.olx.pt/d/anuncio/tv-xiaomi-55-ID{id}.html");
        let db = self.db();
        db.upsert_listing(
            id,
            1,
            "Xiaomi TV 55",
            Some(240.0),
            "EUR",
            &url,
            Some("Coimbra"),
            None,
            None,
        )
        .unwrap();
        db.update_search_stats(1).unwrap();
        url
    }

    fn connect_olx(&self) {
        std::fs::write(self.path(CREDENTIALS_FILE), "[olx]\naccess_token = \"token-123\"\n")
            .unwrap();
    }

    /// The draft text the Draft button shows for a listing, as the browser would submit it
    async fn draft_text(&self, listing_id: i64) -> String {
        let page =
            body_text(self.post(&format!("/campaigns/1/listings/{listing_id}/draft"), &[]).await)
                .await;
        let start = page.find("readonly>").expect("no draft text") + "readonly>".len();
        let end = page[start..].find("</textarea>").unwrap() + start;
        unescape(&page[start..end])
    }

    fn seed_listing(&self, id: i64, title: &str, price: f64) {
        let db = self.db();
        db.upsert_listing(
            id,
            1,
            title,
            Some(price),
            "EUR",
            &format!("https://olx.pt/{id}"),
            Some("Coimbra"),
            None,
            None,
        )
        .unwrap();
        db.update_search_stats(1).unwrap();
    }
}

fn encode_form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, value)| {
            format!("{}={}", urlencoding::encode(name), urlencoding::encode(value))
        })
        .collect::<Vec<_>>()
        .join("&")
}

async fn body_text(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn location(response: &Response) -> String {
    response.headers().get(header::LOCATION).unwrap().to_str().unwrap().to_string()
}

fn set_cookie(response: &Response) -> String {
    response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().to_string()
}

#[tokio::test]
async fn test_home_shows_the_first_chat_step_and_the_disclaimer() {
    let harness = Harness::new(None);

    let response = harness.get("/", None).await;

    let html = body_text(response).await;
    assert!(html.contains("Which product model are you looking for?"), "{html}");
    assert!(html.contains("unofficial, not affiliated with OLX"), "{html}");
}

#[tokio::test]
async fn test_chat_price_step_refuses_a_bad_price_and_keeps_the_step() {
    let harness = Harness::new(None);

    let response =
        harness.post("/chat", &[("step", "price"), ("price_min", "abc"), ("price_max", "")]).await;

    let html = body_text(response).await;
    assert!(html.contains("abc is not a price in euros."), "{html}");
    assert!(html.contains("name=\"price_max\""), "{html}");
}

const ANSWERS: [(&str, &str); 6] = [
    ("product", "Xiaomi TV A2 55"),
    ("price_min", "150"),
    ("price_max", "300"),
    ("place", "Coimbra"),
    ("intent", "discount"),
    ("ceiling", "250"),
];

fn answers_with(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut fields = ANSWERS.to_vec();
    fields.extend_from_slice(extra);
    fields
}

#[tokio::test]
async fn test_price_step_has_number_inputs_and_range_replies() {
    let harness = Harness::new(None);

    let page = body_text(
        harness.post("/chat", &[("step", "product"), ("product", "Xiaomi TV A2 55")]).await,
    )
    .await;

    assert!(page.contains(r#"type="number" name="price_min""#), "{page}");
    assert!(page.contains(r#"type="number" name="price_max""#), "{page}");
    assert!(page.contains(">100€ to 250€</button>"), "{page}");
}

#[tokio::test]
async fn test_place_step_offers_the_saved_town_and_anywhere() {
    let harness = Harness::new(None);
    std::fs::write(harness.path(SETTINGS_FILE), "[olx]\nmy_address = \"Coimbra\"\n").unwrap();

    let page = body_text(
        harness.post("/chat", &[("step", "price"), ("product", "Xiaomi TV A2 55")]).await,
    )
    .await;

    assert!(page.contains(">Coimbra</button>"), "{page}");
    assert!(page.contains(">Anywhere</button>"), "{page}");
}

#[tokio::test]
async fn test_edit_reopens_a_step_with_its_answer_and_keeps_the_others() {
    let harness = Harness::new(None);

    let page = body_text(harness.post("/chat", &answers_with(&[("goto", "price")])).await).await;

    assert!(page.contains(r#"type="number" name="price_min" value="150""#), "{page}");
    assert!(page.contains(r#"name="editing" value="1""#), "{page}");
    assert!(page.contains(r#"name="place" value="Coimbra""#), "{page}");
}

#[tokio::test]
async fn test_changing_an_answer_goes_straight_back_to_the_summary() {
    let harness = Harness::new(None);

    let page = body_text(
        harness.post("/chat", &answers_with(&[("step", "price"), ("editing", "1")])).await,
    )
    .await;

    assert!(page.contains("Campaign summary"), "{page}");
}

#[tokio::test]
async fn test_edit_cannot_jump_to_the_summary() {
    let harness = Harness::new(None);

    let response = harness.post("/chat", &answers_with(&[("goto", "summary")])).await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_chat_rejects_an_unknown_step() {
    let harness = Harness::new(None);

    let response = harness.post("/chat", &[("step", "moon")]).await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_summary_shows_the_count_or_says_it_could_not_count() {
    let harness = Harness::new(None);
    let fields = [
        ("step", "ceiling"),
        ("product", "Xiaomi TV A2 55"),
        ("price_min", ""),
        ("price_max", "300"),
        ("place", "Coimbra"),
        ("intent", "discount"),
        ("ceiling", ""),
    ];

    let html = body_text(harness.post("/chat", &fields).await).await;

    assert!(html.contains("Launch campaign"), "{html}");
    assert!(html.contains(COUNT_FAILED_TEXT), "{html}");
}

#[tokio::test]
async fn test_launch_saves_a_running_campaign_and_redirects_with_the_check_result() {
    let harness = Harness::new(None);
    let fields = [
        ("product", "Xiaomi TV A2 55"),
        ("price_min", ""),
        ("price_max", "300"),
        ("place", "Coimbra"),
        ("intent", "discount"),
        ("ceiling", ""),
        ("action", "launch"),
    ];

    let response = harness.post("/campaigns", &fields).await;

    let campaigns = harness.db().list_campaigns().unwrap();
    assert_eq!(location(&response), CHECK_FAILED_NOTICE);
    assert_eq!(
        campaigns.iter().map(|c| c.status).collect::<Vec<_>>(),
        vec![CampaignStatus::Running]
    );
}

#[tokio::test]
async fn test_save_as_draft_creates_an_inactive_search() {
    let harness = Harness::new(None);
    let fields = [
        ("product", "Xiaomi TV A2 55"),
        ("price_min", ""),
        ("price_max", ""),
        ("place", ""),
        ("intent", "deal"),
        ("ceiling", "250"),
        ("action", "draft"),
    ];

    let response = harness.post("/campaigns", &fields).await;

    let db = harness.db();
    let campaign = db.get_campaign(1).unwrap().unwrap();
    assert_eq!(location(&response), DRAFT_NOTICE);
    assert_eq!(
        (campaign.status, db.get_search(campaign.search_id).unwrap().unwrap().active),
        (CampaignStatus::Draft, false)
    );
}

#[tokio::test]
async fn test_invalid_launch_goes_back_to_the_ceiling_step() {
    let harness = Harness::new(None);
    let fields = [
        ("product", "Xiaomi TV A2 55"),
        ("price_min", ""),
        ("price_max", ""),
        ("place", ""),
        ("intent", "deal"),
        ("ceiling", ""),
        ("action", "launch"),
    ];

    let html = body_text(harness.post("/campaigns", &fields).await).await;

    assert!(html.contains("A deal needs a ceiling: the most you would pay."), "{html}");
}

#[tokio::test]
async fn test_campaign_page_shows_history_and_launch_for_a_draft() {
    let harness = Harness::new(None);
    let id = harness.seed_campaign(CampaignStatus::Draft);
    harness
        .db()
        .record_campaign_event(id, crate::campaign::EventKind::DraftCreated, None, None)
        .unwrap();

    let html = body_text(harness.get(&format!("/campaigns/{id}"), None).await).await;

    assert!(html.contains("action=\"/campaigns/1/start\""), "{html}");
    assert!(html.contains("Draft created"), "{html}");
}

#[tokio::test]
async fn test_pause_then_resume_then_pause_again_is_allowed_but_pausing_twice_is_a_conflict() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);

    let paused = harness.post("/campaigns/1/pause", &[]).await;
    let resumed = harness.post("/campaigns/1/resume", &[]).await;
    let paused_again = harness.post("/campaigns/1/pause", &[]).await;
    let conflict = harness.post("/campaigns/1/pause", &[]).await;
    let status = harness.db().get_campaign(1).unwrap().unwrap().status;

    assert_eq!(
        (
            paused.status(),
            location(&paused),
            resumed.status(),
            paused_again.status(),
            conflict.status(),
            status
        ),
        (
            StatusCode::SEE_OTHER,
            "/campaigns/1".to_string(),
            StatusCode::SEE_OTHER,
            StatusCode::SEE_OTHER,
            StatusCode::CONFLICT,
            CampaignStatus::Paused
        )
    );
}

#[tokio::test]
async fn test_opportunities_filter_by_chip_and_hide_skipped_listings() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "Xiaomi TV urgente", 210.0);
    harness.seed_listing(11, "Xiaomi TV", 240.0);
    harness.post("/campaigns/1/listings/11/skip", &[]).await;

    let urgent = body_text(harness.get("/campaigns/1/opportunities?urgent=1", None).await).await;
    let all = body_text(harness.get("/campaigns/1/opportunities", None).await).await;

    assert!(urgent.contains("Xiaomi TV urgente"), "{urgent}");
    assert!(!urgent.contains("card-11"), "{urgent}");
    assert!(all.contains("Showing 1 of 1 listings"), "{all}");
}

#[tokio::test]
async fn test_delete_hides_the_listing_and_lists_it_under_deleted() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "Xiaomi TV urgente", 210.0);
    harness.seed_listing(11, "Xiaomi TV", 240.0);

    let response = harness.post("/campaigns/1/listings/11/delete", &[]).await;
    let page = body_text(harness.get("/campaigns/1/opportunities", None).await).await;
    let history = body_text(harness.get("/campaigns/1", None).await).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert!(!page.contains("card-11") && page.contains("Deleted listings (1)"), "{page}");
    assert!(history.contains("Deleted an opportunity"), "{history}");
}

#[tokio::test]
async fn test_restore_brings_a_deleted_listing_back() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(11, "Xiaomi TV", 240.0);
    harness.post("/campaigns/1/listings/11/delete", &[]).await;
    harness.post("/campaigns/1/hidden/11/restore", &[]).await;

    let page = body_text(harness.get("/campaigns/1/opportunities", None).await).await;

    assert!(page.contains("card-11"), "{page}");
    assert!(!page.contains("Deleted listings"), "{page}");
}

#[tokio::test]
async fn test_draft_message_is_recorded_and_shows_the_count_and_no_send_button() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "Xiaomi TV", 210.0);

    let html = body_text(harness.post("/campaigns/1/listings/10/draft", &[]).await).await;

    let events = harness.db().list_campaign_events(1).unwrap();
    assert!(html.contains("characters before the sign-off"), "{html}");
    assert!(html.contains("Nothing is sent."), "{html}");
    assert!(!html.contains("Send to seller") && !html.contains("/send"), "{html}");
    assert_eq!(events.len(), 1);
}

#[tokio::test]
async fn test_fixed_price_listing_gets_an_availability_question_not_an_offer() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "TV preço fixo", 210.0);

    let html = body_text(harness.post("/campaigns/1/listings/10/draft", &[]).await).await;

    assert!(html.contains("Ainda está disponível?"), "{html}");
    assert!(!html.contains("Pode fazer"), "{html}");
}

#[tokio::test]
async fn test_draft_shows_why_it_was_built_this_way() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "Xiaomi TV", 280.0);

    let html = body_text(harness.post("/campaigns/1/listings/10/draft", &[]).await).await;

    assert!(html.contains("Why: template: negotiate, formal · offer 230€ = 0.85·P"), "{html}");
}

#[tokio::test]
async fn test_listing_links_that_are_not_web_addresses_are_not_rendered() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness
        .db()
        .upsert_listing(
            10,
            1,
            "Xiaomi TV",
            Some(210.0),
            "EUR",
            "javascript:alert(1)",
            None,
            None,
            None,
        )
        .unwrap();

    let html = body_text(harness.get("/campaigns/1/opportunities", None).await).await;

    assert!(html.contains("Xiaomi TV"), "{html}");
    assert!(!html.contains("javascript:"), "{html}");
}

#[tokio::test]
async fn test_draft_for_a_listing_of_another_search_is_not_found() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_listing(10, "Xiaomi TV", 210.0);
    harness.db().create_search("Other", "x", None, None, None, None, None, None, None).unwrap();
    harness
        .db()
        .upsert_listing(20, 2, "Other", Some(10.0), "EUR", "https://olx.pt/20", None, None, None)
        .unwrap();

    let response = harness.post("/campaigns/1/listings/20/draft", &[]).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_copy_starts_a_new_draft_with_the_same_settings() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);

    let response = harness.post("/campaigns/1/copy", &[]).await;

    let copy = harness.db().get_campaign(2).unwrap().unwrap();
    assert_eq!(
        (location(&response), copy.status, copy.product),
        (
            "/campaigns/2?notice=Campaign%20saved%20as%20a%20draft.".to_string(),
            CampaignStatus::Draft,
            "Xiaomi TV A2 55".to_string()
        )
    );
}

#[tokio::test]
async fn test_settings_save_writes_the_olx_keys_and_redirects() {
    let harness = Harness::new(None);
    let fields = [
        ("town", "Coimbra"),
        ("radius_km", "15"),
        ("district", "Coimbra"),
        ("pickup", "on"),
        ("tone", "formal"),
        ("sign_off", "Gonçalo Gouveia"),
        ("payment_1", "cash"),
        ("payment_2", "mbway"),
        ("payment_3", ""),
        ("payment_4", ""),
    ];

    let response = harness.post("/settings", &fields).await;

    let saved = std::fs::read_to_string(harness.path(SETTINGS_FILE)).unwrap();
    assert_eq!(location(&response), "/settings?saved=1");
    assert!(saved.contains("my_address = \"Coimbra\""), "{saved}");
    assert!(saved.contains("payment_methods = [\"cash\", \"mbway\"]"), "{saved}");
}

#[tokio::test]
async fn test_settings_with_a_bad_radius_show_the_error_and_save_nothing() {
    let harness = Harness::new(None);

    let response = harness.post("/settings", &[("radius_km", "far"), ("tone", "formal")]).await;

    let html = body_text(response).await;
    assert!(html.contains("The radius must be a whole number of km, up to 500."), "{html}");
    assert!(!harness.path(SETTINGS_FILE).exists());
}

#[tokio::test]
async fn test_settings_preview_uses_the_tone_and_the_top_payment() {
    let harness = Harness::new(None);
    let fields = [
        ("town", "Coimbra"),
        ("radius_km", "10"),
        ("tone", "formal"),
        ("pickup", "on"),
        ("payment_1", "cash"),
    ];

    let html = body_text(harness.post("/settings/preview", &fields).await).await;

    assert!(html.contains("Posso ir buscar a Coimbra e pagar em mão."), "{html}");
}

#[tokio::test]
async fn test_connection_status_reads_the_token_presence_only() {
    let harness = Harness::new(None);
    std::fs::write(harness.path(CREDENTIALS_FILE), "[olx]\naccess_token = \"t\"\n").unwrap();

    let html = body_text(harness.get("/", None).await).await;

    assert!(html.contains("OLX connected"), "{html}");
    assert!(!html.contains("access_token"), "{html}");
}

#[tokio::test]
async fn test_static_assets_are_served_without_a_login() {
    let harness = Harness::new(Some(SECRET));

    let script = harness.get("/assets/htmx.min.js", None).await;
    let stylesheet = harness.get("/assets/app.css", None).await;

    assert_eq!(
        (script.status(), script.headers()[header::CONTENT_TYPE].to_str().unwrap().to_string()),
        (StatusCode::OK, "text/javascript; charset=utf-8".to_string())
    );
    assert_eq!(stylesheet.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_pages_redirect_to_login_without_the_key() {
    let harness = Harness::new(Some(SECRET));

    let response = harness.get("/", None).await;

    assert_eq!(
        (response.status(), location(&response)),
        (StatusCode::SEE_OTHER, "/login".to_string())
    );
}

#[tokio::test]
async fn test_login_with_a_wrong_key_is_refused() {
    let harness = Harness::new(Some(SECRET));

    let response = harness.post("/login", &[("key", "guess")]).await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(body_text(response).await.contains("That key is not right."));
}

#[tokio::test]
async fn test_login_sets_an_http_only_same_site_cookie_that_opens_the_ui() {
    let harness = Harness::new(Some(SECRET));

    let login = harness.post("/login", &[("key", SECRET)]).await;
    let cookie = set_cookie(&login);
    let pair = cookie.split(';').next().unwrap().to_string();
    let page = harness.get("/", Some(&pair)).await;

    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Strict"), "{cookie}");
    assert_eq!(page.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_api_key_header_also_opens_the_ui() {
    let harness = Harness::new(Some(SECRET));

    let response = harness.get_with_header("/", ("x-api-key", SECRET)).await;

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_cross_site_post_is_refused_even_with_the_key() {
    let harness = Harness::new(Some(SECRET));

    let response = harness
        .post_with(
            "/chat",
            &[("step", "product"), ("product", "x")],
            &[("sec-fetch-site", "cross-site"), ("x-api-key", SECRET)],
        )
        .await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_post_through_a_docker_port_mapping_passes_the_same_origin_check() {
    let harness = Harness::new(None);
    let mapped = [
        ("host", "127.0.0.1:18080"),
        ("origin", "http://127.0.0.1:18080"),
        ("sec-fetch-site", "same-origin"),
    ];

    let response =
        harness.post_with("/chat", &[("step", "product"), ("product", "ps5")], &mapped).await;

    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert!(response.status().is_success() || response.status().is_redirection());
}

#[tokio::test]
async fn test_htmx_request_gets_an_hx_redirect_instead_of_a_303() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);

    let response = harness.post_with("/campaigns/1/pause", &[], &[("hx-request", "true")]).await;

    assert_eq!(response.headers()["hx-redirect"], "/campaigns/1");
}

impl Harness {
    async fn get_with_header(&self, uri: &str, header_pair: (&str, &str)) -> Response {
        let request = Request::builder()
            .method("GET")
            .uri(uri)
            .header(header_pair.0, header_pair.1)
            .body(Body::empty())
            .unwrap();
        self.send(request).await
    }
}

fn unescape(html: &str) -> String {
    html.replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn send_uri(listing_id: i64) -> String {
    format!("/campaigns/1/listings/{listing_id}/send")
}

#[tokio::test]
async fn test_send_button_shows_only_when_olx_is_connected() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    let before = body_text(harness.post("/campaigns/1/listings/10/draft", &[]).await).await;
    harness.connect_olx();

    let after = body_text(harness.post("/campaigns/1/listings/10/draft", &[]).await).await;

    assert!(!before.contains("Send to seller"), "{before}");
    assert!(after.contains("Send to seller"), "{after}");
}

#[tokio::test]
async fn test_send_sends_the_draft_once_and_records_it() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    let url = harness.seed_ad(10);
    harness.connect_olx();
    let text = harness.draft_text(10).await;

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;
    let history = body_text(harness.get("/campaigns/1", None).await).await;

    assert!(page.contains("Sent ✓"), "{page}");
    assert_eq!(harness.sender.calls(), vec![(url, text)]);
    assert!(history.contains("Message sent"), "{history}");
}

#[tokio::test]
async fn test_send_refuses_text_that_is_not_the_draft() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    harness.connect_olx();

    let page =
        body_text(harness.post(&send_uri(10), &[("text", "Olá, vendes por 50€?")]).await).await;

    assert!(page.contains("The draft changed. Draft it again."), "{page}");
    assert_eq!(harness.sender.calls(), Vec::<(String, String)>::new());
}

#[tokio::test]
async fn test_send_refuses_a_second_message_for_the_same_listing() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    harness.connect_olx();
    let text = harness.draft_text(10).await;
    harness.post(&send_uri(10), &[("text", &text)]).await;

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;

    assert!(page.contains("Already sent"), "{page}");
    assert_eq!(harness.sender.calls().len(), 1);
}

impl Harness {
    /// Two listings with drafts; the first message is sent, so the second must wait its turn
    async fn send_first_of_two(&self) -> String {
        self.seed_campaign(CampaignStatus::Running);
        self.seed_ad(10);
        self.seed_ad(11);
        self.connect_olx();
        let first = self.draft_text(10).await;
        let second = self.draft_text(11).await;
        self.post(&send_uri(10), &[("text", &first)]).await;
        second
    }
}

#[tokio::test]
async fn test_send_queues_a_second_message_with_a_countdown() {
    let harness = Harness::new(None);
    let second = harness.send_first_of_two().await;

    let page = body_text(harness.post(&send_uri(11), &[("text", &second)]).await).await;
    let queue = body_text(harness.get("/queue", None).await).await;

    assert!(page.contains("sends in about <strong>2:00</strong>"), "{page}");
    assert!(page.contains("/campaigns/1/listings/11/send/cancel"), "{page}");
    assert!(queue.contains("Xiaomi TV 55") && queue.contains("/queue/2/cancel"), "{queue}");
}

#[tokio::test]
async fn test_queued_message_goes_two_minutes_after_the_first() {
    let harness = Harness::new(None);
    let second = harness.send_first_of_two().await;
    harness.post(&send_uri(11), &[("text", &second)]).await;
    let calls_while_waiting = harness.sender.calls().len();

    harness.clock.advance(MESSAGE_SPACING);
    harness.state.outbox.drain().await;
    let page = body_text(harness.get(&send_uri(11), None).await).await;

    assert_eq!(calls_while_waiting, 1);
    assert_eq!(harness.sender.calls().len(), 2);
    assert!(page.contains("Sent ✓"), "{page}");
}

#[tokio::test]
async fn test_cancelled_message_is_not_sent() {
    let harness = Harness::new(None);
    let second = harness.send_first_of_two().await;
    harness.post(&send_uri(11), &[("text", &second)]).await;

    let page = body_text(harness.post(&format!("{}/cancel", send_uri(11)), &[]).await).await;
    harness.clock.advance(MESSAGE_SPACING);
    harness.state.outbox.drain().await;
    let queue = body_text(harness.get("/queue", None).await).await;

    assert!(page.contains("Cancelled. Nothing was sent."), "{page}");
    assert_eq!(harness.sender.calls().len(), 1);
    assert!(!queue.contains("<li>"), "{queue}");
}

#[tokio::test]
async fn test_cancel_from_the_queue_panel() {
    let harness = Harness::new(None);
    let second = harness.send_first_of_two().await;
    harness.post(&send_uri(11), &[("text", &second)]).await;

    let queue = body_text(harness.post("/queue/2/cancel", &[]).await).await;

    assert!(!queue.contains("<li>"), "{queue}");
    assert_eq!(
        harness.state.outbox.latest_for(11).unwrap().state,
        crate::server::queue::State::Cancelled
    );
}

#[tokio::test]
async fn test_a_message_sent_by_the_cli_holds_back_the_ui() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    harness.connect_olx();
    let text = harness.draft_text(10).await;
    let db = harness.db();
    let now = crate::outbox::Clock::now(harness.clock.as_ref());
    let crate::db::Claim::Granted(claim) =
        db.claim_message_slot("https://www.olx.pt/d/anuncio/other-ID9.html", None, now).unwrap()
    else {
        panic!("the slot should be free");
    };
    db.finish_message_send(claim, true, now).unwrap();

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;

    assert!(page.contains("Queued"), "{page}");
    assert_eq!(harness.sender.calls(), Vec::<(String, String)>::new());
}

#[tokio::test]
async fn test_an_ad_messaged_from_the_cli_is_already_sent_in_the_ui() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    let url = harness.seed_ad(10);
    harness.connect_olx();
    let text = harness.draft_text(10).await;
    let db = harness.db();
    let now = crate::outbox::Clock::now(harness.clock.as_ref());
    let crate::db::Claim::Granted(claim) = db.claim_message_slot(&url, None, now).unwrap() else {
        panic!("the slot should be free");
    };
    db.finish_message_send(claim, true, now).unwrap();

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;

    assert!(page.contains("Already sent"), "{page}");
    assert_eq!(harness.sender.calls(), Vec::<(String, String)>::new());
}

#[tokio::test]
async fn test_send_error_is_shown_and_nothing_is_recorded() {
    let harness = Harness::with_sender(None, FakeSender::failing("The chat box did not open"));
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    harness.connect_olx();
    let text = harness.draft_text(10).await;

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;

    assert!(page.contains("Not sent: The chat box did not open"), "{page}");
    assert!(!harness.db().message_sent_for(10).unwrap());
}

#[tokio::test]
async fn test_send_without_olx_connected_is_refused() {
    let harness = Harness::new(None);
    harness.seed_campaign(CampaignStatus::Running);
    harness.seed_ad(10);
    let text = harness.draft_text(10).await;

    let page = body_text(harness.post(&send_uri(10), &[("text", &text)]).await).await;

    assert!(page.contains("OLX is not connected"), "{page}");
    assert_eq!(harness.sender.calls(), Vec::<(String, String)>::new());
}

const OR_KEY: &str = "sk-or-v1-very-secret-wxyz";

fn llm_location(notice: &str) -> String {
    format!("/settings?notice={}#ai-model", urlencoding::encode(notice))
}

fn reach_request_cap(harness: &Harness) {
    std::fs::write(
        harness.path(SETTINGS_FILE),
        "[llm]\nprovider = \"anthropic\"\nmonthly_cap = \"1 requests\"\n",
    )
    .unwrap();
    crate::llm::usage::UsageLedger::in_dir(harness.dir.path())
        .record(&crate::llm::usage::current_month(), 0.0)
        .unwrap();
}

#[tokio::test]
async fn test_llm_key_is_saved_and_only_shown_masked() {
    let harness = Harness::new(None);

    let response = harness.post("/settings/llm/key", &[("api_key", &format!(" {OR_KEY} "))]).await;
    let html = body_text(harness.get("/settings", None).await).await;

    let credentials = std::fs::read_to_string(harness.path(CREDENTIALS_FILE)).unwrap();
    assert_eq!(location(&response), llm_location("Saved the OpenRouter key."));
    assert!(credentials.contains(OR_KEY), "the key is stored in credentials.toml");
    assert!(html.contains("sk-or-…wxyz") && !html.contains("very-secret"), "{html}");
}

#[tokio::test]
async fn test_llm_bad_key_is_rejected_without_echoing_it() {
    let harness = Harness::new(None);

    let html =
        body_text(harness.post("/settings/llm/key", &[("api_key", "sk-ant-very-secret")]).await)
            .await;

    assert!(
        html.contains("starts with &#34;sk-or-&#34;") || html.contains("starts with"),
        "{html}"
    );
    assert!(!html.contains("very-secret"), "{html}");
    assert!(!harness.path(CREDENTIALS_FILE).exists());
}

#[tokio::test]
async fn test_llm_empty_key_asks_for_one_and_keeps_the_saved_key() {
    let harness = Harness::new(None);
    harness.post("/settings/llm/key", &[("api_key", OR_KEY)]).await;

    let html = body_text(harness.post("/settings/llm/key", &[("api_key", " ")]).await).await;

    let credentials = std::fs::read_to_string(harness.path(CREDENTIALS_FILE)).unwrap();
    assert!(html.contains("Paste an OpenRouter key first"), "{html}");
    assert!(credentials.contains(OR_KEY));
}

#[tokio::test]
async fn test_llm_disconnect_deletes_the_key() {
    let harness = Harness::new(None);
    harness.post("/settings/llm/key", &[("api_key", OR_KEY)]).await;

    let response = harness.post("/settings/llm/disconnect", &[]).await;
    let html = body_text(harness.get("/settings", None).await).await;

    let credentials = std::fs::read_to_string(harness.path(CREDENTIALS_FILE)).unwrap();
    assert_eq!(location(&response), llm_location("Disconnected: the OpenRouter key is deleted."));
    assert!(!credentials.contains(OR_KEY));
    assert!(html.contains("No key saved."), "{html}");
}

#[tokio::test]
async fn test_llm_provider_shows_the_auto_model_then_the_override() {
    let harness = Harness::new(None);

    harness.post("/settings/llm/model", &[("provider", "anthropic"), ("model", "")]).await;
    let auto = body_text(harness.get("/settings", None).await).await;
    harness
        .post("/settings/llm/model", &[("provider", "anthropic"), ("model", "anthropic/claude-x")])
        .await;
    let pinned = body_text(harness.get("/settings", None).await).await;

    let fallback = crate::llm::fallback_model("anthropic").unwrap();
    assert!(auto.contains(&format!("{fallback} (auto, cheapest)")), "{auto}");
    assert!(auto.contains("<option value=\"anthropic\" selected>"), "{auto}");
    assert!(pinned.contains("value=\"anthropic/claude-x\""), "{pinned}");
}

#[tokio::test]
async fn test_llm_bad_model_shows_the_error_and_saves_nothing() {
    let harness = Harness::new(None);

    let html = body_text(
        harness.post("/settings/llm/model", &[("provider", "anthropic"), ("model", "haiku")]).await,
    )
    .await;

    assert!(html.contains("OpenRouter id"), "{html}");
    assert!(!harness.path(SETTINGS_FILE).exists());
}

#[tokio::test]
async fn test_llm_cap_is_saved_cleared_and_validated() {
    let harness = Harness::new(None);

    let saved =
        harness.post("/settings/llm/cap", &[("cap_unit", "eur"), ("cap_amount", "2,5")]).await;
    let stored = std::fs::read_to_string(harness.path(SETTINGS_FILE)).unwrap();
    let bad = body_text(
        harness.post("/settings/llm/cap", &[("cap_unit", "requests"), ("cap_amount", "-1")]).await,
    )
    .await;
    let cleared = harness.post("/settings/llm/cap", &[("cap_unit", ""), ("cap_amount", "9")]).await;

    assert_eq!(location(&saved), llm_location("Saved the monthly cap."));
    assert!(stored.contains("monthly_cap = \"2.50 eur\""), "{stored}");
    assert!(bad.contains("positive whole number"), "{bad}");
    assert_eq!(location(&cleared), llm_location("Removed the monthly cap."));
    assert!(!std::fs::read_to_string(harness.path(SETTINGS_FILE)).unwrap().contains("monthly_cap"));
}

#[tokio::test]
async fn test_llm_page_says_paused_at_the_cap() {
    let harness = Harness::new(None);
    reach_request_cap(&harness);

    let html = body_text(harness.get("/settings", None).await).await;

    assert!(html.contains("Monthly cap reached"), "{html}");
    assert!(html.contains("<option value=\"requests\" selected>"), "{html}");
}

#[tokio::test]
async fn test_llm_test_at_the_cap_refuses_before_any_request() {
    let harness = Harness::new(None);
    harness.post("/settings/llm/key", &[("api_key", OR_KEY)]).await;
    reach_request_cap(&harness);

    let html = body_text(harness.post("/settings/llm/test", &[]).await).await;

    assert!(html.contains("The monthly LLM cap of 1 requests is reached"), "{html}");
    assert!(!html.contains("very-secret"), "{html}");
}

#[tokio::test]
async fn test_llm_test_without_a_key_explains_the_setup() {
    let harness = Harness::new(None);

    let html = body_text(harness.post("/settings/llm/test", &[]).await).await;

    assert!(html.contains("Set llm.api_key and llm.provider first"), "{html}");
}
