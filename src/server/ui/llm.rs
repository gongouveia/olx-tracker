//! Settings → Connections → AI model: the `OpenRouter` key, provider, model, Test, Disconnect
//! and the monthly usage cap. The key is only ever shown masked and never put back in a field.

use axum::{
    extract::{Form, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};

use crate::api::RetryPolicy;
use crate::auth::CredentialStore;
use crate::llm::client::OPENROUTER_BASE_URL;
use crate::llm::models::{ModelCache, providers};
use crate::llm::setup::{self, AUTO_SUFFIX};
use crate::llm::usage::{UsageCap, current_month};
use crate::preferences::Preferences;
use crate::server::AppState;
use crate::settings::SettingsStore;

use super::forms::{LlmCapForm, LlmKeyForm, LlmModelForm};
use super::settings::{settings_page, settings_store};
use super::{UiError, redirect};

const SECTION_ANCHOR: &str = "#ai-model";
const KEY_SAVED: &str = "Saved the OpenRouter key.";
const KEY_MISSING: &str = "Paste an OpenRouter key first, or use Disconnect to remove one.";
const DISCONNECTED: &str = "Disconnected: the OpenRouter key is deleted.";
const MODEL_SAVED: &str = "Saved the AI provider and model.";
const CAP_SAVED: &str = "Saved the monthly cap.";
const CAP_CLEARED: &str = "Removed the monthly cap.";
const NO_CAP_UNIT: &str = "";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceView {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

/// What the AI model section shows. It holds no key: only its masked form.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LlmView {
    pub masked_key: Option<String>,
    pub providers: Vec<ChoiceView>,
    /// The model in use, e.g. `anthropic/claude-haiku-5.5 (auto, cheapest)`
    pub model: Option<String>,
    pub pinned: String,
    pub cap_units: Vec<ChoiceView>,
    pub cap_amount: String,
    pub usage: String,
    pub paused: bool,
    pub notice: Option<String>,
    pub error: Option<String>,
}

pub fn credential_store(state: &AppState) -> CredentialStore {
    CredentialStore::beside(&state.config_path)
}

/// The section's state, read from the stores without touching the network
pub fn llm_view(
    state: &AppState,
    notice: Option<String>,
    error: Option<String>,
) -> anyhow::Result<LlmView> {
    let settings = settings_store(state);
    let masked_key = credential_store(state).llm_api_key()?.as_ref().map(setup::mask_key);
    let provider = settings.llm_provider()?.unwrap_or_default();
    let model = setup::offline_model(&settings)?.map(|model| {
        let suffix = if model.auto { AUTO_SUFFIX } else { "" };
        format!("{}{suffix}", model.id)
    });
    let guard = setup::usage_guard(&settings)?;
    let month = current_month();
    let usage = guard.ledger.load(&month);
    Ok(LlmView {
        masked_key,
        providers: provider_choices(&settings, &provider),
        model,
        pinned: settings.llm_model()?.unwrap_or_default(),
        cap_units: cap_choices(guard.cap),
        cap_amount: guard.cap.map(|cap| cap.amount()).unwrap_or_default(),
        usage: format!(
            "{month}: {} requests, about €{:.2} (estimated from the token counts and model prices)",
            usage.requests, usage.cost_eur
        ),
        paused: guard.is_paused(&month),
        notice,
        error,
    })
}

fn provider_choices(settings: &SettingsStore, current: &str) -> Vec<ChoiceView> {
    let models = ModelCache::in_dir(settings.dir()).load_any().unwrap_or_default();
    let mut names = providers(&models);
    if !current.is_empty() && !names.iter().any(|name| name == current) {
        names.push(current.to_owned());
    }
    std::iter::once((String::new(), "Not set".to_owned()))
        .chain(names.into_iter().map(|name| (name.clone(), name)))
        .map(|(value, label)| ChoiceView { selected: value == current, value, label })
        .collect()
}

fn cap_choices(cap: Option<UsageCap>) -> Vec<ChoiceView> {
    let current = cap.map_or(NO_CAP_UNIT, |cap| cap.unit());
    [
        (NO_CAP_UNIT, "No cap"),
        (crate::llm::usage::EUR_UNIT, "€ per month"),
        (crate::llm::usage::REQUESTS_UNIT, "requests per month"),
    ]
    .into_iter()
    .map(|(value, label)| ChoiceView {
        value: value.to_owned(),
        label: label.to_owned(),
        selected: value == current,
    })
    .collect()
}

fn done(headers: &HeaderMap, notice: &str) -> Response {
    let location = format!("/settings?notice={}{SECTION_ANCHOR}", urlencoding::encode(notice));
    redirect(headers, &location)
}

/// The whole settings page with an error in the AI model section
fn failed(state: &AppState, message: String) -> Result<Response, UiError> {
    let fields = Preferences::load(&settings_store(state))?.to_fields();
    Ok(settings_page(state, fields, None, false, llm_view(state, None, Some(message))?)?
        .into_response())
}

pub async fn save_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LlmKeyForm>,
) -> Result<Response, UiError> {
    match setup::parse_api_key(&form.api_key) {
        Ok(Some(key)) => {
            credential_store(&state).set_llm_api_key(Some(&key))?;
            Ok(done(&headers, KEY_SAVED))
        }
        Ok(None) => failed(&state, KEY_MISSING.to_owned()),
        Err(err) => failed(&state, err.to_string()),
    }
}

pub async fn disconnect(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, UiError> {
    credential_store(&state).set_llm_api_key(None)?;
    Ok(done(&headers, DISCONNECTED))
}

pub async fn save_model(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LlmModelForm>,
) -> Result<Response, UiError> {
    let parsed = setup::parse_provider(&form.provider)
        .and_then(|provider| Ok((provider, setup::parse_model(&form.model)?)));
    match parsed {
        Ok((provider, model)) => {
            let settings = settings_store(&state);
            settings.set_llm_provider(provider)?;
            settings.set_llm_model(model)?;
            Ok(done(&headers, MODEL_SAVED))
        }
        Err(err) => failed(&state, err.to_string()),
    }
}

pub async fn save_cap(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LlmCapForm>,
) -> Result<Response, UiError> {
    let settings = settings_store(&state);
    if form.cap_unit.trim() == NO_CAP_UNIT {
        settings.set_llm_monthly_cap(None)?;
        return Ok(done(&headers, CAP_CLEARED));
    }
    match UsageCap::parse(&form.cap_unit, &form.cap_amount) {
        Ok(cap) => {
            settings.set_llm_monthly_cap(Some(&cap.to_string()))?;
            Ok(done(&headers, CAP_SAVED))
        }
        Err(err) => failed(&state, err.to_string()),
    }
}

/// One tiny request, like `olx-tracker llm test`
pub async fn test(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, UiError> {
    let retry = RetryPolicy::from_config(&state.config.api);
    let outcome = setup::test_connection(
        &credential_store(&state),
        &settings_store(&state),
        retry,
        OPENROUTER_BASE_URL,
    )
    .await;
    match outcome {
        Ok(message) => Ok(done(&headers, &message)),
        Err(err) => {
            tracing::warn!("OpenRouter test failed: {err:#}");
            failed(&state, format!("{err:#}"))
        }
    }
}
