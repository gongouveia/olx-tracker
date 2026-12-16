//! A visible Chrome-family window with its own profile, driven over the `DevTools` protocol.
//!
//! `login` and `message` both use the profile in [`PROFILE_DIR`], so the OLX session from a
//! sign-in done by hand carries over to later runs.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::process::Child;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// Profile folder of the OLX browser window, kept beside the config file
pub const PROFILE_DIR: &str = ".olx-browser-profile";

/// Error text when the user closes the window (or the browser crashes) mid-task
pub const WINDOW_CLOSED: &str = "The browser window was closed";

const ACTIVE_PORT_FILE: &str = "DevToolsActivePort";
const BROWSER_START_TIMEOUT: Duration = Duration::from_secs(30);
const BROWSER_EXIT_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_ACK_TIMEOUT: Duration = Duration::from_secs(2);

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

/// The OLX browser profile beside a file in the config folder, such as `credentials.toml`
pub fn profile_beside(file: &Path) -> PathBuf {
    file.parent().unwrap_or_else(|| Path::new("")).join(PROFILE_DIR)
}

/// Chrome, Edge or Chromium: the browsers that speak the `DevTools` protocol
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
        "The browser did not start. If an OLX window from an earlier run is still open, close \
         it and try again"
    )
}

/// Chrome ignores a relative `--user-data-dir` and opens the user's everyday profile instead,
/// where remote debugging is off; the default `--config config.toml` gives a relative one
fn absolute_profile(profile_dir: &Path) -> Result<PathBuf> {
    std::path::absolute(profile_dir)
        .with_context(|| format!("Failed to resolve the browser profile {}", profile_dir.display()))
}

/// A browser window opened on `url`, with the address of its `DevTools` endpoint
pub struct Window {
    child: Child,
    pub devtools_url: String,
}

impl Window {
    pub async fn open(browser: &Path, profile_dir: &Path, url: &str) -> Result<Self> {
        let profile_dir = &absolute_profile(profile_dir)?;
        std::fs::create_dir_all(profile_dir).with_context(|| {
            format!("Failed to create the browser profile {}", profile_dir.display())
        })?;
        let port_file = profile_dir.join(ACTIVE_PORT_FILE);
        // Left over from an earlier run; a missing file is the normal case
        let _ = std::fs::remove_file(&port_file);

        let mut child = tokio::process::Command::new(browser)
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check"])
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Failed to start {}", browser.display()))?;

        match wait_for_debugger(&port_file).await {
            Ok(devtools_url) => Ok(Self { child, devtools_url }),
            Err(error) => {
                let _ = child.kill().await;
                Err(error)
            }
        }
    }

    /// Waits for the browser to exit after [`Cdp::close_browser`], killing it if it lingers
    pub async fn wait_closed(mut self) {
        if tokio::time::timeout(BROWSER_EXIT_TIMEOUT, self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}

/// One `DevTools` connection: sends commands and waits for their replies, skipping events
pub struct Cdp {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    pub async fn connect(devtools_url: &str) -> Result<Self> {
        let (ws, _) = tokio_tungstenite::connect_async(devtools_url)
            .await
            .context("Failed to reach the browser")?;
        Ok(Self { ws, next_id: 0 })
    }

    /// A browser-level command
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.request(method, params, None).await
    }

    /// A command for one page, through the session `Target.attachToTarget` returned
    pub async fn call_in(&mut self, session: &str, method: &str, params: Value) -> Result<Value> {
        self.request(method, params, Some(session)).await
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            request["sessionId"] = json!(session);
        }
        self.ws.send(Message::Text(request.to_string().into())).await.context(WINDOW_CLOSED)?;
        loop {
            let message = match self.ws.next().await {
                Some(Ok(message)) => message,
                Some(Err(error)) => return Err(anyhow::Error::new(error).context(WINDOW_CLOSED)),
                None => bail!(WINDOW_CLOSED),
            };
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => bail!(WINDOW_CLOSED),
                _ => continue,
            };
            let mut reply: Value =
                serde_json::from_str(text.as_str()).context("Unexpected reply from the browser")?;
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = reply.get("error") {
                let detail =
                    error["message"].as_str().map_or_else(|| error.to_string(), str::to_owned);
                bail!("The browser refused {method}: {detail}");
            }
            return Ok(reply["result"].take());
        }
    }

    /// Closing (rather than killing) lets the browser save the OLX session for the next run.
    /// Waits for the browser to hang up, so the request is not lost with a dropped connection.
    pub async fn close_browser(mut self) {
        if self.call_no_wait("Browser.close").await.is_ok() {
            let drain = async { while let Some(Ok(_)) = self.ws.next().await {} };
            let _ = tokio::time::timeout(CLOSE_ACK_TIMEOUT, drain).await;
        }
    }

    async fn call_no_wait(&mut self, method: &str) -> Result<()> {
        self.next_id += 1;
        let request = json!({ "id": self.next_id, "method": method });
        self.ws.send(Message::Text(request.to_string().into())).await.context(WINDOW_CLOSED)
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A stand-in browser for tests: answers each command through a handler, records them all.

    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;
    use tokio_tungstenite::tungstenite::Message;

    /// (method, params, sessionId) of every command the fake received
    pub type Calls = Vec<(String, Value, Option<String>)>;

    /// Starts the fake. The handler returns a command's result, or an error message.
    /// It stops after `Browser.close` or when the client hangs up.
    pub async fn start<F>(mut handler: F) -> (String, JoinHandle<Calls>)
    where
        F: FnMut(&str, &Value) -> Result<Value, String> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/browser/fake", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut calls = Calls::new();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(text.as_str()).unwrap();
                let method = request["method"].as_str().unwrap().to_string();
                let params = request.get("params").cloned().unwrap_or(Value::Null);
                let session = request["sessionId"].as_str().map(str::to_owned);
                calls.push((method.clone(), params.clone(), session));
                if method == "Browser.close" {
                    break;
                }
                let event = json!({"method": "Target.targetInfoChanged", "params": {}});
                ws.send(Message::Text(event.to_string().into())).await.unwrap();
                let reply = match handler(&method, &params) {
                    Ok(result) => json!({"id": request["id"], "result": result}),
                    Err(message) => json!({"id": request["id"], "error": {"message": message}}),
                };
                ws.send(Message::Text(reply.to_string().into())).await.unwrap();
            }
            calls
        });
        (url, handle)
    }

    pub fn methods(calls: &Calls) -> Vec<&str> {
        calls.iter().map(|(method, _, _)| method.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn test_profile_path_is_made_absolute() {
        let profile = absolute_profile(Path::new(PROFILE_DIR)).unwrap();
        assert!(profile.is_absolute(), "{}", profile.display());
        assert!(profile.ends_with(PROFILE_DIR));
    }

    #[test]
    fn test_browser_candidates_include_path_entries() {
        assert!(browser_candidates().iter().any(|p| p.ends_with("chromium")));
    }

    #[tokio::test]
    async fn test_call_skips_events_and_returns_result() {
        let (url, server) = fake::start(|method, _| Ok(json!({ "echo": method }))).await;
        let mut cdp = Cdp::connect(&url).await.unwrap();

        let result = cdp.call_in("S1", "Page.reload", json!({})).await.unwrap();
        cdp.close_browser().await;

        assert_eq!(result, json!({ "echo": "Page.reload" }));
        let calls = server.await.unwrap();
        assert_eq!(calls[0].2.as_deref(), Some("S1"));
        assert_eq!(fake::methods(&calls), ["Page.reload", "Browser.close"]);
    }

    #[tokio::test]
    async fn test_call_reports_browser_error() {
        let (url, _server) = fake::start(|_, _| Err("nope".to_string())).await;
        let mut cdp = Cdp::connect(&url).await.unwrap();

        let err = cdp.call("Storage.getCookies", json!({})).await.unwrap_err();

        assert_eq!(err.to_string(), "The browser refused Storage.getCookies: nope");
    }

    #[tokio::test]
    async fn test_call_reports_closed_window() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/devtools/browser/fake", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let _ = ws.next().await;
            let _ = ws.close(None).await;
        });
        let mut cdp = Cdp::connect(&url).await.unwrap();

        let err = cdp.call("Storage.getCookies", json!({})).await.unwrap_err();

        assert!(err.to_string().contains(WINDOW_CLOSED), "{err}");
    }

    #[tokio::test]
    async fn test_open_reports_missing_browser() {
        let dir = tempfile::tempdir().unwrap();

        let result =
            Window::open(&dir.path().join("no-such-browser"), &dir.path().join(PROFILE_DIR), "x")
                .await;

        let err = result.err().unwrap();
        assert!(err.to_string().contains("Failed to start"), "{err}");
    }
}
