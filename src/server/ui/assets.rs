use axum::{
    http::header,
    response::{IntoResponse, Response},
};

// htmx 2.0.11 (https://htmx.org), vendored unmodified from the npm package htmx.org@2.0.11,
// dist/htmx.min.js. Licence: 0BSD (the package's LICENSE file). sha256 d6fdc75f204e6bdefa99b69bf1e6d4ac69b8a364f77929f45c13476b4000f717
const HTMX: &[u8] = include_bytes!("assets/htmx-2.0.11.min.js");
const STYLESHEET: &str = include_str!("assets/app.css");
const ONE_DAY_SECONDS: u32 = 86_400;

pub async fn htmx() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8".to_string()),
            (header::CACHE_CONTROL, format!("public, max-age={ONE_DAY_SECONDS}")),
        ],
        HTMX,
    )
        .into_response()
}

pub async fn stylesheet() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8".to_string()),
            (header::CACHE_CONTROL, format!("public, max-age={ONE_DAY_SECONDS}")),
        ],
        STYLESHEET,
    )
        .into_response()
}
