//! `olx-tracker login`: captures the OLX token from a sign-in the user does by hand.
//!
//! Opens an ordinary, visible browser window on OLX's login page and reads the token OLX sets
//! once the user has signed in. Nothing is typed or clicked for the user, and the password
//! never passes through this program.
//!
//! The window uses its own profile folder, so the OLX session survives between runs and a later
//! `login` usually gets a fresh token without asking for the password again.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, TimeDelta, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tracing::debug;

use super::jwt;
use crate::secret::Secret;

/// Profile folder of the login window, kept beside the config file
pub const PROFILE_DIR: &str = ".olx-browser-profile";

const ACTIVE_PORT_FILE: &str = "DevToolsActivePort";
const ACCESS_TOKEN_COOKIE: &str = "access_token";
const POLL_INTERVAL: Duration = Duration::from_secs(2);
const BROWSER_START_TIMEOUT: Duration = Duration::from_secs(30);
const BROWSER_EXIT_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_ACK_TIMEOUT: Duration = Duration::from_secs(2);
const CLOSED_EARLY: &str = "The browser window was closed before OLX issued a token";

type Browser = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, Deserialize)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
}

#[derive(Deserialize)]
struct CdpReply {
    id: Option<u64>,
    result: Option<CookieList>,
    error: Option<serde_json::Value>,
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

fn browser_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let base = PathBuf::from(base);
                paths.push(base.join(r"Google\Chrome\Application\chrome.exe"));
                paths.push(base.join(r"Microsoft\Edge\Application\msedge.exe"));
                paths.push(base.join(r"Chromium\Application\chrome.exe"));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for app in ["Google Chrome", "Microsoft Edge", "Chromium"] {
            paths.push(PathBuf::from(format!("/Applications/{app}.app/Contents/MacOS/{app}")));
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in [
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
                "microsoft-edge",
            ] {
                paths.push(dir.join(name));
            }
        }
    }
    paths
}

/// Chrome, Edge or Chromium, the browsers that let a program read their cookies
pub fn find_browser() -> Option<PathBuf> {
    browser_candidates().into_iter().find(|path| path.is_file())
}

/// The browser's `DevTools` address, from the file Chrome writes when started with port 0
fn parse_active_port(content: &str) -> Option<String> {
    let mut lines = content.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    path.starts_with("/devtools/browser/").then(|| format!("ws://127.0.0.1:{port}{path}"))
}

async fn wait_for_debugger(port_file: &Path) -> Result<String> {
    let deadline = tokio::time::Instant::now() + BROWSER_START_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if let Some(url) =
            std::fs::read_to_string(port_file).ok().as_deref().and_then(parse_active_port)
        {
            return Ok(url);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!(
        "The browser did not start. If an OLX login window from an earlier run is still open, \
         close it and try again"
    )
}

async fn send(browser: &mut Browser, id: u64, method: &str) -> Result<()> {
    let request = json!({ "id": id, "method": method }).to_string();
    browser.send(Message::Text(request.into())).await.context(CLOSED_EARLY)
}

async fn list_cookies(browser: &mut Browser, id: u64) -> Result<Vec<Cookie>> {
    send(browser, id, "Storage.getCookies").await?;
    loop {
        let Some(Ok(message)) = browser.next().await else {
            bail!(CLOSED_EARLY);
        };
        let text = match message {
            Message::Text(text) => text,
            Message::Close(_) => bail!(CLOSED_EARLY),
            _ => continue,
        };
        let reply: CdpReply =
            serde_json::from_str(text.as_str()).context("Unexpected reply from the browser")?;
        if reply.id != Some(id) {
            continue;
        }
        if let Some(error) = reply.error {
            bail!("The browser refused to list cookies: {error}");
        }
        return Ok(reply.result.map(|list| list.cookies).unwrap_or_default());
    }
}

async fn poll_for_token(browser: &mut Browser, poll: Duration) -> Result<Secret> {
    let mut id = 0;
    loop {
        id += 1;
        let cookies = list_cookies(browser, id).await?;
        debug!("Checked {} cookies for an OLX token", cookies.len());
        if let Some(token) = pick_access_token(&cookies, Utc::now()) {
            return Ok(token);
        }
        tokio::time::sleep(poll).await;
    }
}

/// Closing (rather than killing) lets the browser save the OLX session for the next login.
/// Waits for the browser to hang up, so the request is not lost with a dropped connection.
async fn close_browser(browser: &mut Browser) {
    if send(browser, 0, "Browser.close").await.is_ok() {
        let drain = async { while let Some(Ok(_)) = browser.next().await {} };
        let _ = tokio::time::timeout(CLOSE_ACK_TIMEOUT, drain).await;
    }
}

/// Watches the browser at `ws_url` until OLX sets a token, then asks the browser to close
pub async fn watch_for_token(ws_url: &str, timeout: Duration, poll: Duration) -> Result<Secret> {
    let (mut browser, _) =
        tokio_tungstenite::connect_async(ws_url).await.context("Failed to reach the browser")?;
    let outcome = tokio::time::timeout(timeout, poll_for_token(&mut browser, poll)).await;
    close_browser(&mut browser).await;
    outcome.unwrap_or_else(|_| {
        bail!(
            "No OLX token after {} s. Finish signing in within the window, or copy the token \
             by hand and run: olx-tracker set olx.access_token",
            timeout.as_secs()
        )
    })
}

/// Chrome ignores a relative `--user-data-dir` and opens the user's everyday profile instead,
/// where remote debugging is off; the default `--config config.toml` gives a relative one
fn absolute_profile(profile_dir: &Path) -> Result<PathBuf> {
    std::path::absolute(profile_dir)
        .with_context(|| format!("Failed to resolve the browser profile {}", profile_dir.display()))
}

/// Opens the login window and returns the token once the user has signed in
pub async fn capture_access_token(options: &LoginOptions) -> Result<Secret> {
    let profile_dir = absolute_profile(&options.profile_dir)?;
    std::fs::create_dir_all(&profile_dir).with_context(|| {
        format!("Failed to create the browser profile {}", profile_dir.display())
    })?;
    let port_file = profile_dir.join(ACTIVE_PORT_FILE);
    // Left over from an earlier run; a missing file is the normal case
    let _ = std::fs::remove_file(&port_file);

    let mut child = tokio::process::Command::new(&options.browser)
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check"])
        .arg(&options.login_url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Failed to start {}", options.browser.display()))?;

    let result = match wait_for_debugger(&port_file).await {
        Ok(ws_url) => watch_for_token(&ws_url, options.timeout, POLL_INTERVAL).await,
        Err(error) => Err(error),
    };

    if tokio::time::timeout(BROWSER_EXIT_TIMEOUT, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::jwt::fake_token;
    use tokio::net::TcpListener;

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

    #[test]
    fn test_parse_active_port() {
        assert_eq!(
            parse_active_port("53211\n/devtools/browser/abc-123\n"),
            Some("ws://127.0.0.1:53211/devtools/browser/abc-123".to_string())
        );
        assert_eq!(parse_active_port(""), None);
        assert_eq!(parse_active_port("53211\n"), None);
        assert_eq!(parse_active_port("port\n/devtools/browser/x"), None);
        assert_eq!(parse_active_port("1\n/devtools/page/x"), None);
    }

    #[test]
    fn test_browser_candidates_include_path_entries() {
        let candidates = browser_candidates();
        assert!(candidates.iter().any(|p| p.ends_with("chromium")));
    }

    /// Fake browser: answers each cookie request with the next batch, records the methods called
    async fn fake_browser(
        batches: Vec<Vec<Cookie>>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/browser/fake", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut batches = batches.into_iter();
            let mut methods = Vec::new();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
                let method = request["method"].as_str().unwrap().to_string();
                methods.push(method.clone());
                if method == "Browser.close" {
                    break;
                }
                let cookies: Vec<serde_json::Value> = batches
                    .next()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|c| json!({"name": c.name, "value": c.value, "domain": c.domain}))
                    .collect();
                let event = json!({"method": "Target.targetInfoChanged", "params": {}});
                ws.send(Message::Text(event.to_string().into())).await.unwrap();
                let reply = json!({"id": request["id"], "result": {"cookies": cookies}});
                ws.send(Message::Text(reply.to_string().into())).await.unwrap();
            }
            methods
        });
        (url, handle)
    }

    #[tokio::test]
    async fn test_watch_waits_for_login_then_closes_browser() {
        let token = olx_token(Utc::now() + TimeDelta::minutes(20));
        let batches = vec![
            vec![],
            vec![cookie("other", "x", ".olx.pt")],
            vec![cookie("access_token", &token, ".olx.pt")],
        ];
        let (url, server) = fake_browser(batches).await;

        let found =
            watch_for_token(&url, Duration::from_secs(5), Duration::from_millis(1)).await.unwrap();

        assert_eq!(found.expose(), token);
        assert_eq!(
            server.await.unwrap(),
            ["Storage.getCookies", "Storage.getCookies", "Storage.getCookies", "Browser.close"]
        );
    }

    #[tokio::test]
    async fn test_watch_times_out_and_still_closes_browser() {
        let (url, server) = fake_browser(vec![]).await;

        let err = watch_for_token(&url, Duration::from_millis(50), Duration::from_millis(5))
            .await
            .unwrap_err();

        assert!(err.to_string().contains("No OLX token"), "{err}");
        assert_eq!(server.await.unwrap().last().map(String::as_str), Some("Browser.close"));
    }

    #[tokio::test]
    async fn test_watch_reports_window_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/browser/fake", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let _ = ws.next().await;
            let _ = ws.close(None).await;
        });

        let err = watch_for_token(&url, Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap_err();

        assert!(err.to_string().contains(CLOSED_EARLY), "{err}");
    }

    #[tokio::test]
    async fn test_watch_reports_browser_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/browser/fake", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            if let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
                let reply = json!({"id": request["id"], "error": {"message": "nope"}});
                ws.send(Message::Text(reply.to_string().into())).await.unwrap();
            }
            let _ = ws.next().await;
        });

        let err = watch_for_token(&url, Duration::from_secs(5), Duration::from_millis(1))
            .await
            .unwrap_err();

        assert!(err.to_string().contains("refused to list cookies"), "{err}");
    }

    #[test]
    fn test_profile_path_is_made_absolute() {
        let profile = absolute_profile(Path::new(PROFILE_DIR)).unwrap();
        assert!(profile.is_absolute(), "{}", profile.display());
        assert!(profile.ends_with(PROFILE_DIR));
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
