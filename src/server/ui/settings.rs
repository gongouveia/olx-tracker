use axum::{
    extract::{Form, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Response},
};

use crate::preferences::Preferences;
use crate::server::AppState;
use crate::settings::SettingsStore;

use super::forms::{SavedQuery, SettingsForm};
use super::llm::{LlmView, llm_view};
use super::views::{self, PreviewFragment, SettingsPage};
use super::{UiError, current_hour, open_db, redirect, render};

const SAVED_PATH: &str = "/settings?saved=1";

pub fn settings_store(state: &AppState) -> SettingsStore {
    SettingsStore::beside(&state.config_path)
}

pub async fn page(
    State(state): State<AppState>,
    Query(query): Query<SavedQuery>,
) -> Result<Html<String>, UiError> {
    let fields = Preferences::load(&settings_store(&state))?.to_fields();
    let notice = Some(query.notice).filter(|notice| !notice.is_empty());
    let llm = llm_view(&state, notice, None)?;
    settings_page(&state, fields, None, !query.saved.is_empty(), llm)
}

pub async fn save(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SettingsForm>,
) -> Result<Response, UiError> {
    let fields = form.into_fields();
    match Preferences::from_fields(&fields) {
        Ok(preferences) => {
            preferences.save(&settings_store(&state))?;
            Ok(redirect(&headers, SAVED_PATH))
        }
        Err(message) => {
            let llm = llm_view(&state, None, None)?;
            Ok(settings_page(&state, fields, Some(message), false, llm)?.into_response())
        }
    }
}

pub async fn preview(Form(form): Form<SettingsForm>) -> Result<Html<String>, UiError> {
    let fields = form.into_fields();
    render(&PreviewFragment { preview: views::preview(&fields, current_hour()) })
}

pub fn settings_page(
    state: &AppState,
    fields: crate::preferences::PreferenceFields,
    error: Option<String>,
    saved: bool,
    llm: LlmView,
) -> Result<Html<String>, UiError> {
    let db = open_db(state)?;
    let nav = views::nav(&db, state)?;
    let preview = views::preview(&fields, current_hour());
    render(&SettingsPage { nav, form: views::settings_view(fields, error), preview, saved, llm })
}
