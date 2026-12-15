//! `olx-tracker login`: captures the OLX token from a sign-in the user does by hand.
//!
//! Opens an ordinary, visible browser window on OLX's login page and reads the token OLX sets
//! once the user has signed in. Nothing is typed or clicked for the user, and the password
//! never passes through this program.
//!
//! The window uses its own profile folder, so the OLX session survives between runs and a later
//! `login` usually gets a fresh token without asking for the password again.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::json;
use tracing::debug;

use super::jwt;
use crate::browser::{Cdp, Window};
use crate::secret::Secret;

const ACCESS_TOKEN_COOKIE: &str = "access_token";
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
}

#[derive(Deserialize)]
struct CookieList {
    cookies: Vec<Cookie>,
}

#[derive(Debug, Clone)]
pub struct LoginOptions {
    pub browser: PathBuf,
    pub profile_dir: PathBuf,
    pub login_url: String,
    pub timeout: Duration,
}

/// A token this close to expiry is not worth saving
const MIN_REMAINING: TimeDelta = TimeDelta::seconds(60);

/// The OLX-issued token among the cookies, preferring the one named `access_token`
pub fn pick_access_token(cookies: &[Cookie], now: DateTime<Utc>) -> Option<Secret> {
    cookies
        .iter()
        .filter(|cookie| cookie.domain.contains("olx.") && jwt::is_olx_issued(&cookie.value))
        .filter_map(|cookie| {
            let expires = jwt::expires_at(&cookie.value)?;
            (expires - now > MIN_REMAINING).then_some((cookie, expires))
        })
        .max_by_key(|(cookie, expires)| (cookie.name == ACCESS_TOKEN_COOKIE, *expires))
        .map(|(cookie, _)| Secret::new(cookie.value.clone()))
}

async fn poll_for_token(cdp: &mut Cdp, poll: Duration) -> Result<Secret> {
    loop {
        let reply = cdp.call("Storage.getCookies", json!({})).await?;
        let list: CookieList =
            serde_json::from_value(reply).context("Unexpected cookie list from the browser")?;
        debug!("Checked {} cookies for an OLX token", list.cookies.len());
        if let Some(token) = pick_access_token(&list.cookies, Utc::now()) {
            return Ok(token);
        }
        tokio::time::sleep(poll).await;
    }
}

/// Watches the browser at `devtools_url` until OLX sets a token, then asks the browser to close
pub async fn watch_for_token(
    devtools_url: &str,
    timeout: Duration,
    poll: Duration,
) -> Result<Secret> {
    let mut cdp = Cdp::connect(devtools_url).await?;
    let outcome = tokio::time::timeout(timeout, poll_for_token(&mut cdp, poll)).await;
    cdp.close_browser().await;
    outcome.unwrap_or_else(|_| {
        bail!(
            "No OLX token after {} s. Finish signing in within the window, or copy the token \
             by hand and run: olx-tracker set olx.access_token",
            timeout.as_secs()
        )
    })
}

/// Opens the login window and returns the token once the user has signed in
pub async fn capture_access_token(options: &LoginOptions) -> Result<Secret> {
    let window = Window::open(&options.browser, &options.profile_dir, &options.login_url).await?;
    let result = watch_for_token(&window.devtools_url, options.timeout, POLL_INTERVAL).await;
    window.wait_closed().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::jwt::fake_token;
    use crate::browser::{PROFILE_DIR, fake};

    fn olx_token(expires: DateTime<Utc>) -> String {
        fake_token(&json!({"iss": "https://auth.olx.pt/", "exp": expires.timestamp()}))
    }

    fn cookie(name: &str, value: &str, domain: &str) -> Cookie {
        Cookie { name: name.to_string(), value: value.to_string(), domain: domain.to_string() }
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    #[test]
    fn test_pick_prefers_access_token_cookie() {
        let later = olx_token(now() + TimeDelta::hours(2));
        let access = olx_token(now() + TimeDelta::minutes(20));
        let cookies =
            [cookie("id_token", &later, ".olx.pt"), cookie("access_token", &access, ".olx.pt")];
        assert_eq!(pick_access_token(&cookies, now()).unwrap().expose(), access);
    }

    #[test]
    fn test_pick_falls_back_to_latest_olx_token() {
        let soon = olx_token(now() + TimeDelta::minutes(5));
        let later = olx_token(now() + TimeDelta::minutes(20));
        let cookies = [cookie("a", &soon, "www.olx.pt"), cookie("b", &later, "www.olx.pt")];
        assert_eq!(pick_access_token(&cookies, now()).unwrap().expose(), later);
    }

    #[test]
    fn test_pick_ignores_expired_foreign_and_opaque_values() {
        let expired = olx_token(now() - TimeDelta::minutes(1));
        let nearly = olx_token(now() + TimeDelta::seconds(30));
        let google = fake_token(&json!({"iss": "https://accounts.google.com", "exp": 2e9}));
        let fresh = olx_token(now() + TimeDelta::minutes(20));
        let cookies = [
            cookie("access_token", &expired, ".olx.pt"),
            cookie("access_token", &nearly, ".olx.pt"),
            cookie("access_token", &google, ".olx.pt"),
            cookie("session", "opaque", ".olx.pt"),
            cookie("access_token", &fresh, ".example.com"),
        ];
        assert!(pick_access_token(&cookies, now()).is_none());
    }

    /// A fake browser whose cookie jar is the next batch on each `Storage.getCookies`
    async fn browser_with_cookies(
        batches: Vec<Vec<Cookie>>,
    ) -> (String, tokio::task::JoinHandle<fake::Calls>) {
        let mut batches = batches.into_iter();
        fake::start(move |_, _| {
            let cookies: Vec<serde_json::Value> = batches
                .next()
                .unwrap_or_default()
                .into_iter()
                .map(|c| json!({"name": c.name, "value": c.value, "domain": c.domain}))
                .collect();
            Ok(json!({ "cookies": cookies }))
        })
        .await
    }

    #[tokio::test]
    async fn test_watch_waits_for_login_then_closes_browser() {
        let token = olx_token(Utc::now() + TimeDelta::minutes(20));
        let batches = vec![
            vec![],
            vec![cookie("other", "x", ".olx.pt")],
            vec![cookie("access_token", &token, ".olx.pt")],
        ];
        let (url, server) = browser_with_cookies(batches).await;

        let found =
            watch_for_token(&url, Duration::from_secs(5), Duration::from_millis(1)).await.unwrap();

        assert_eq!(found.expose(), token);
        let calls = server.await.unwrap();
        assert_eq!(
            fake::methods(&calls),
            ["Storage.getCookies", "Storage.getCookies", "Storage.getCookies", "Browser.close"]
        );
    }

    #[tokio::test]
    async fn test_watch_times_out_and_still_closes_browser() {
        let (url, server) = browser_with_cookies(vec![]).await;

        let err = watch_for_token(&url, Duration::from_millis(50), Duration::from_millis(5))
            .await
            .unwrap_err();

        assert!(err.to_string().contains("No OLX token"), "{err}");
        let calls = server.await.unwrap();
        assert_eq!(fake::methods(&calls).last(), Some(&"Browser.close"));
    }

    #[tokio::test]
    async fn test_capture_reports_missing_browser() {
        let dir = tempfile::tempdir().unwrap();
        let options = LoginOptions {
            browser: dir.path().join("no-such-browser"),
            profile_dir: dir.path().join(PROFILE_DIR),
            login_url: "https://www.olx.pt/myaccount/".to_string(),
            timeout: Duration::from_secs(1),
        };

        let err = capture_access_token(&options).await.unwrap_err();

        assert!(err.to_string().contains("Failed to start"), "{err}");
    }
}
