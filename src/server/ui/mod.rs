//! Browser UI served by `serve`: askama pages and htmx fragments, next to the JSON API.
//! Nothing here calls a model except the Test button in Settings → AI model. A message goes to a
//! seller only when the user presses Send on a draft they can see, at once or after waiting its
//! turn in the queue (see `send`).

mod assets;
mod auth;
mod campaigns;
mod forms;
mod llm;
mod send;
mod settings;
mod views;

#[cfg(test)]
mod tests;

use askama::Template;
use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    middleware::{from_fn, from_fn_with_state},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{Local, Timelike};

use crate::db::Database;
use crate::server::AppState;

const HX_REQUEST: &str = "hx-request";
const HX_REDIRECT: &str = "hx-redirect";
const SERVER_ERROR_MESSAGE: &str = "Something went wrong. The server log has the details.";

pub fn routes(state: AppState) -> Router<AppState> {
    let public = Router::new()
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/assets/htmx.min.js", get(assets::htmx))
        .route("/assets/app.css", get(assets::stylesheet));
    let protected = Router::new()
        .route("/", get(campaigns::home))
        .route("/chat", post(campaigns::chat_step))
        .route("/campaigns", post(campaigns::create))
        .route("/campaigns/:id", get(campaigns::show))
        .route("/campaigns/:id/opportunities", get(campaigns::opportunities))
        .route("/campaigns/:id/pause", post(campaigns::pause))
        .route("/campaigns/:id/resume", post(campaigns::resume))
        .route("/campaigns/:id/start", post(campaigns::start))
        .route("/campaigns/:id/check", post(campaigns::check))
        .route("/campaigns/:id/copy", post(campaigns::copy))
        .route("/campaigns/:id/listings/:listing_id/draft", post(campaigns::draft))
        .route("/campaigns/:id/listings/:listing_id/send", post(send::send).get(send::status))
        .route("/campaigns/:id/listings/:listing_id/send/cancel", post(send::cancel))
        .route("/queue", get(send::queue))
        .route("/queue/:entry_id/cancel", post(send::cancel_queued))
        .route("/campaigns/:id/listings/:listing_id/skip", post(campaigns::skip))
        .route("/campaigns/:id/listings/:listing_id/delete", post(campaigns::delete))
        .route("/campaigns/:id/hidden/:listing_id/restore", post(campaigns::restore))
        .route("/campaigns/:id/listings/:listing_id/bought", post(campaigns::bought))
        .route("/settings", get(settings::page).post(settings::save))
        .route("/settings/preview", post(settings::preview))
        .route("/settings/llm/key", post(llm::save_key))
        .route("/settings/llm/disconnect", post(llm::disconnect))
        .route("/settings/llm/model", post(llm::save_model))
        .route("/settings/llm/cap", post(llm::save_cap))
        .route("/settings/llm/test", post(llm::test))
        .layer(from_fn_with_state(state, auth::require_access));
    public.merge(protected).layer(from_fn(auth::reject_cross_site))
}

#[derive(Debug)]
pub struct UiError {
    status: StatusCode,
    message: String,
}

impl UiError {
    fn not_found(message: &str) -> Self {
        Self { status: StatusCode::NOT_FOUND, message: message.to_string() }
    }

    fn bad_request(message: &str) -> Self {
        Self { status: StatusCode::BAD_REQUEST, message: message.to_string() }
    }

    fn conflict(message: &str) -> Self {
        Self { status: StatusCode::CONFLICT, message: message.to_string() }
    }
}

impl From<anyhow::Error> for UiError {
    fn from(err: anyhow::Error) -> Self {
        tracing::error!("UI request failed: {err:?}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: SERVER_ERROR_MESSAGE.to_string(),
        }
    }
}

impl IntoResponse for UiError {
    fn into_response(self) -> Response {
        let body = views::ErrorFragment { message: self.message }
            .render()
            .unwrap_or_else(|_| SERVER_ERROR_MESSAGE.to_string());
        (self.status, Html(body)).into_response()
    }
}

fn render<T: Template>(template: &T) -> Result<Html<String>, UiError> {
    let body = template.render().map_err(anyhow::Error::from)?;
    Ok(Html(body))
}

fn open_db(state: &AppState) -> Result<Database, UiError> {
    Ok(Database::open(&state.db_path)?)
}

/// htmx requests get an `HX-Redirect` header; plain form posts get a normal 303 redirect.
fn redirect(headers: &HeaderMap, location: &str) -> Response {
    if headers.contains_key(HX_REQUEST) {
        ([(HX_REDIRECT, location.to_string())], StatusCode::OK).into_response()
    } else {
        Redirect::to(location).into_response()
    }
}

fn current_hour() -> u32 {
    Local::now().hour()
}
