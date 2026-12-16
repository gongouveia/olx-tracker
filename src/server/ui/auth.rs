use askama::Template;
use axum::{
    extract::{Form, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;

use crate::server::AppState;

use super::views::LoginPage;
use super::{UiError, redirect, render};

const COOKIE_NAME: &str = "olx_tracker_key";
const API_KEY_HEADER: &str = "x-api-key";
const LOGIN_PATH: &str = "/login";
const HOME_PATH: &str = "/";
const SAME_SITE_HEADER: &str = "sec-fetch-site";
const SAME_ORIGIN: &str = "same-origin";
const SAME_SITE_NONE: &str = "none";
const HTTP_SCHEME: &str = "http://";
const HTTPS_SCHEME: &str = "https://";
const WRONG_KEY: &str = "That key is not right.";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct LoginForm {
    pub key: String,
}

pub async fn require_access(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    if has_access(&state, &headers) {
        next.run(request).await
    } else {
        redirect(&headers, LOGIN_PATH)
    }
}

pub async fn reject_cross_site(headers: HeaderMap, request: Request, next: Next) -> Response {
    let safe_method = matches!(*request.method(), Method::GET | Method::HEAD);
    if safe_method || is_same_origin(&headers) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "Cross-site requests are refused.").into_response()
    }
}

pub async fn login_page(State(state): State<AppState>) -> Result<Response, UiError> {
    if state.api_key.is_none() {
        return Ok(Redirect::to(HOME_PATH).into_response());
    }
    Ok(render(&LoginPage { error: None })?.into_response())
}

pub async fn login(
    State(state): State<AppState>,
    Form(form): Form<LoginForm>,
) -> Result<Response, UiError> {
    let Some(expected) = state.api_key.as_ref() else {
        return Ok(Redirect::to(HOME_PATH).into_response());
    };
    if !expected.matches(&form.key) {
        let page = LoginPage { error: Some(WRONG_KEY.to_string()) };
        let body = page.render().map_err(anyhow::Error::from)?;
        return Ok((StatusCode::UNAUTHORIZED, axum::response::Html(body)).into_response());
    }
    let cookie = format!(
        "{COOKIE_NAME}={}; Path=/; HttpOnly; SameSite=Strict",
        urlencoding::encode(&form.key)
    );
    Ok(([(header::SET_COOKIE, cookie)], Redirect::to(HOME_PATH)).into_response())
}

fn has_access(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(expected) = state.api_key.as_ref() else {
        return true;
    };
    let from_header = headers.get(API_KEY_HEADER).and_then(|value| value.to_str().ok());
    let from_cookie = cookie_value(headers, COOKIE_NAME)
        .and_then(|value| urlencoding::decode(&value).ok().map(std::borrow::Cow::into_owned));
    from_header.is_some_and(|key| expected.matches(key))
        || from_cookie.is_some_and(|key| expected.matches(&key))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(cookie_name, _)| *cookie_name == name)
        .map(|(_, value)| value.to_string())
}

fn is_same_origin(headers: &HeaderMap) -> bool {
    let fetch_site_ok = headers
        .get(SAME_SITE_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|site| site == SAME_ORIGIN || site == SAME_SITE_NONE);
    let origin_ok = headers.get(header::ORIGIN).is_none_or(|origin| {
        let origin = origin.to_str().unwrap_or_default();
        let host = headers.get(header::HOST).and_then(|host| host.to_str().ok());
        let authority =
            origin.strip_prefix(HTTP_SCHEME).or_else(|| origin.strip_prefix(HTTPS_SCHEME));
        authority.is_some() && authority == host
    });
    fetch_site_ok && origin_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, value.parse().unwrap());
        }
        map
    }

    #[test]
    fn test_cookie_is_found_among_others() {
        let map = headers(&[("cookie", "theme=dark; olx_tracker_key=abc%20def; x=1")]);
        assert_eq!(cookie_value(&map, COOKIE_NAME).as_deref(), Some("abc%20def"));
    }

    #[test]
    fn test_missing_cookie_is_none() {
        let map = headers(&[("cookie", "theme=dark")]);
        assert_eq!(cookie_value(&map, COOKIE_NAME), None);
    }

    #[test]
    fn test_same_origin_request_is_allowed() {
        let map = headers(&[
            ("host", "127.0.0.1:8080"),
            ("origin", "http://127.0.0.1:8080"),
            ("sec-fetch-site", "same-origin"),
        ]);
        assert!(is_same_origin(&map));
    }

    #[test]
    fn test_cross_site_request_is_refused() {
        let map = headers(&[("host", "127.0.0.1:8080"), ("sec-fetch-site", "cross-site")]);
        assert!(!is_same_origin(&map));
    }

    #[test]
    fn test_foreign_origin_is_refused() {
        let map = headers(&[("host", "127.0.0.1:8080"), ("origin", "https://evil.example")]);
        assert!(!is_same_origin(&map));
    }

    #[test]
    fn test_request_without_origin_headers_is_allowed() {
        assert!(is_same_origin(&HeaderMap::new()));
    }
}
