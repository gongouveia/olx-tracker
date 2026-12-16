//! `olx-tracker message`: sends one chat message to the seller of one ad.
//!
//! Drives the same visible, signed-in browser window as `login`: opens the ad, clicks the chat
//! button, types the text, and asks the user to confirm before clicking send. One command sends
//! one message; nothing here runs from the daemon.
//!
//! Selectors come from a `DevTools` recording of sending a message by hand on olx.pt.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::Url;
use serde_json::{Value, json};

use crate::browser::{Cdp, Window};

const CHAT_BUTTON: &str = "[data-testid='chat-button']";
const MESSAGE_BOX: &str = "[data-testid='chat-form-container'] textarea";
/// The submit button, else the button beside the text box (where the recording clicked)
const SEND_BUTTON: &str = "[data-testid='chat-form-container'] form button[type='submit'], \
                           [data-testid='chat-form-container'] form > div > div > div:nth-of-type(2) button";
const OLX_COUNTRY_DOMAINS: [&str; 7] = ["pt", "pl", "ua", "ro", "bg", "kz", "uz"];
const MAX_MESSAGE_CHARS: usize = 2000;

/// How long to wait for each step, and how often to look
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub step: Duration,
    pub poll: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self { step: Duration::from_secs(30), poll: Duration::from_millis(500) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Cancelled,
}

/// Accepts only an OLX ad page (`https://www.olx.pt/d/...`), so the command cannot be pointed
/// at another site
pub fn validate_ad_url(url: &str) -> Result<Url> {
    let parsed = Url::parse(url).with_context(|| format!("Not a valid URL: {url}"))?;
    let host = parsed.host_str().unwrap_or_default();
    let domain = host.strip_prefix("www.").unwrap_or(host);
    let is_olx =
        domain.strip_prefix("olx.").is_some_and(|country| OLX_COUNTRY_DOMAINS.contains(&country));
    if parsed.scheme() != "https" || !is_olx || !parsed.path().starts_with("/d/") {
        bail!("Not an OLX ad: expected a link like https://www.olx.pt/d/anuncio/...");
    }
    Ok(parsed)
}

pub fn validate_text(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() {
        bail!("The message is empty");
    }
    if text.chars().count() > MAX_MESSAGE_CHARS {
        bail!("The message is longer than {MAX_MESSAGE_CHARS} characters");
    }
    Ok(text)
}

/// A JavaScript string literal for `value`
fn js(value: &str) -> String {
    json!(value).to_string()
}

async fn eval(cdp: &mut Cdp, session: &str, expression: &str) -> Result<Value> {
    let mut reply = cdp
        .call_in(
            session,
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
        )
        .await?;
    if reply.get("exceptionDetails").is_some() {
        bail!("A script failed on the OLX page");
    }
    Ok(reply["result"]["value"].take())
}

async fn wait_until(
    cdp: &mut Cdp,
    session: &str,
    condition: &str,
    waits: Waits,
    failure: &str,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + waits.step;
    loop {
        if eval(cdp, session, condition).await? == Value::Bool(true) {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("{failure}");
        }
        tokio::time::sleep(waits.poll).await;
    }
}

fn exists(selector: &str) -> String {
    format!("!!document.querySelector({})", js(selector))
}

fn box_holds(text: &str) -> String {
    format!("document.querySelector({})?.value === {}", js(MESSAGE_BOX), js(text))
}

/// Clicks the middle of the element with real mouse events, as a person would
async fn click(cdp: &mut Cdp, session: &str, selector: &str) -> Result<()> {
    let locate = format!(
        "(() => {{ const el = document.querySelector({}); if (!el) return null; \
         el.scrollIntoView({{block: 'center'}}); const r = el.getBoundingClientRect(); \
         return {{x: r.left + r.width / 2, y: r.top + r.height / 2}}; }})()",
        js(selector)
    );
    let point = eval(cdp, session, &locate).await?;
    let (Some(x), Some(y)) = (point["x"].as_f64(), point["y"].as_f64()) else {
        bail!("Could not find {selector} on the OLX page");
    };
    for kind in ["mousePressed", "mouseReleased"] {
        let event = json!({ "type": kind, "x": x, "y": y, "button": "left", "clickCount": 1 });
        cdp.call_in(session, "Input.dispatchMouseEvent", event).await?;
    }
    Ok(())
}

/// Attaches to the tab showing the OLX page
async fn page_session(cdp: &mut Cdp, waits: Waits) -> Result<String> {
    let deadline = tokio::time::Instant::now() + waits.step;
    let target_id = loop {
        let targets = cdp.call("Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"].as_array().and_then(|infos| {
            infos.iter().find(|info| {
                info["type"] == "page" && info["url"].as_str().is_some_and(|u| u.contains("olx."))
            })
        });
        if let Some(id) = page.and_then(|info| info["targetId"].as_str()) {
            break id.to_owned();
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("The OLX page did not open");
        }
        tokio::time::sleep(waits.poll).await;
    };
    let attached = cdp
        .call("Target.attachToTarget", json!({ "targetId": target_id, "flatten": true }))
        .await?;
    attached["sessionId"]
        .as_str()
        .map(str::to_owned)
        .context("The browser did not attach to the OLX page")
}

/// Types `text` into the ad's chat, asks `confirm`, and sends only if it says yes
pub async fn send_in(
    cdp: &mut Cdp,
    text: &str,
    waits: Waits,
    confirm: impl FnOnce() -> Result<bool>,
) -> Result<Outcome> {
    let session = page_session(cdp, waits).await?;

    let no_chat = "No chat button on this ad: it may be your own ad, sold, or removed";
    wait_until(cdp, &session, &exists(CHAT_BUTTON), waits, no_chat).await?;
    click(cdp, &session, CHAT_BUTTON).await?;

    let no_box = "The chat box did not open. Are you signed in? Run `olx-tracker login`, then \
                  try again";
    wait_until(cdp, &session, &exists(MESSAGE_BOX), waits, no_box).await?;
    click(cdp, &session, MESSAGE_BOX).await?;
    // insertText produces the input events OLX's page listens to; setting .value would not
    cdp.call_in(&session, "Input.insertText", json!({ "text": text })).await?;
    let not_typed = "The message could not be typed into the chat box";
    wait_until(cdp, &session, &box_holds(text), waits, not_typed).await?;

    if !confirm()? {
        return Ok(Outcome::Cancelled);
    }

    click(cdp, &session, SEND_BUTTON).await?;
    let not_sent = "OLX did not take the message: the chat box still holds it";
    wait_until(cdp, &session, &box_holds(""), waits, not_sent).await?;
    Ok(Outcome::Sent)
}

/// Opens `ad_url` in the OLX browser window, sends `text` after confirmation, closes the window
pub async fn send_message(
    browser: &std::path::Path,
    profile_dir: &std::path::Path,
    ad_url: &Url,
    text: &str,
    confirm: impl FnOnce() -> Result<bool>,
) -> Result<Outcome> {
    let window = Window::open(browser, profile_dir, ad_url.as_str()).await?;
    let outcome = match Cdp::connect(&window.devtools_url).await {
        Ok(mut cdp) => {
            let outcome = send_in(&mut cdp, text, Waits::default(), confirm).await;
            cdp.close_browser().await;
            outcome
        }
        Err(error) => Err(error),
    };
    window.wait_closed().await;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::fake;

    const TEXT: &str = "Olá! Ainda está disponível?";

    fn quick() -> Waits {
        Waits { step: Duration::from_millis(100), poll: Duration::from_millis(1) }
    }

    /// A fake OLX tab. `missing` lists selectors the page never shows; `stuck` keeps the
    /// message box from clearing after send.
    async fn olx_page(
        missing: &'static [&'static str],
        stuck: bool,
    ) -> (String, tokio::task::JoinHandle<fake::Calls>) {
        let mut typed = String::new();
        let mut sent = false;
        fake::start(move |method, params| match method {
            "Target.getTargets" => Ok(json!({"targetInfos": [
                {"targetId": "W", "type": "service_worker", "url": "https://www.olx.pt/sw.js"},
                {"targetId": "T1", "type": "page", "url": "https://www.olx.pt/d/anuncio/x"}
            ]})),
            "Target.attachToTarget" => Ok(json!({"sessionId": "S1"})),
            "Input.insertText" => {
                typed = params["text"].as_str().unwrap().to_owned();
                Ok(json!({}))
            }
            "Input.dispatchMouseEvent" => Ok(json!({})),
            "Runtime.evaluate" => {
                let expression = params["expression"].as_str().unwrap();
                let shown = |selector: &str| {
                    !missing.contains(&selector) && expression.contains(&js(selector))
                };
                let value = if expression.contains("getBoundingClientRect") {
                    if shown(SEND_BUTTON) && !stuck {
                        sent = true;
                    }
                    let visible = [CHAT_BUTTON, MESSAGE_BOX, SEND_BUTTON].into_iter().any(shown);
                    if visible { json!({"x": 10.5, "y": 20.0}) } else { Value::Null }
                } else if expression.starts_with("!!") {
                    json!([CHAT_BUTTON, MESSAGE_BOX].into_iter().any(shown))
                } else {
                    let current = if sent { "" } else { typed.as_str() };
                    json!(expression.ends_with(&format!("=== {}", js(current))))
                };
                Ok(json!({"result": {"type": "object", "value": value}}))
            }
            other => Err(format!("unexpected {other}")),
        })
        .await
    }

    async fn run(
        missing: &'static [&'static str],
        stuck: bool,
        answer: bool,
    ) -> (Result<Outcome>, fake::Calls) {
        let (url, server) = olx_page(missing, stuck).await;
        let mut cdp = Cdp::connect(&url).await.unwrap();
        let outcome = send_in(&mut cdp, TEXT, quick(), || Ok(answer)).await;
        cdp.close_browser().await;
        (outcome, server.await.unwrap())
    }

    fn mouse_clicks(calls: &fake::Calls) -> usize {
        calls
            .iter()
            .filter(|(m, p, _)| m == "Input.dispatchMouseEvent" && p["type"] == "mousePressed")
            .count()
    }

    #[tokio::test]
    async fn test_confirmed_message_is_typed_and_sent() {
        let (outcome, calls) = run(&[], false, true).await;

        assert_eq!(outcome.unwrap(), Outcome::Sent);
        let typed: Vec<_> = calls
            .iter()
            .filter(|(m, _, _)| m == "Input.insertText")
            .map(|(_, p, _)| &p["text"])
            .collect();
        assert_eq!(typed, [TEXT]);
        assert_eq!(mouse_clicks(&calls), 3);
    }

    #[tokio::test]
    async fn test_page_commands_go_to_the_ad_tab() {
        let (_, calls) = run(&[], false, true).await;

        let attach = calls.iter().find(|(m, _, _)| m == "Target.attachToTarget").unwrap();
        assert_eq!(attach.1["targetId"], "T1");
        assert!(
            calls
                .iter()
                .filter(|(m, _, _)| m.starts_with("Runtime.") || m.starts_with("Input."))
                .all(|(_, _, session)| session.as_deref() == Some("S1"))
        );
    }

    #[tokio::test]
    async fn test_declined_message_is_not_sent() {
        let (outcome, calls) = run(&[], false, false).await;

        assert_eq!(outcome.unwrap(), Outcome::Cancelled);
        assert_eq!(mouse_clicks(&calls), 2, "only the chat button and the text box");
        assert_eq!(fake::methods(&calls).last(), Some(&"Browser.close"));
    }

    #[tokio::test]
    async fn test_ad_without_chat_button() {
        let (outcome, calls) = run(&[CHAT_BUTTON], false, true).await;

        assert!(outcome.unwrap_err().to_string().contains("No chat button"));
        assert_eq!(mouse_clicks(&calls), 0);
    }

    #[tokio::test]
    async fn test_chat_box_missing_suggests_login() {
        let (outcome, calls) = run(&[MESSAGE_BOX], false, true).await;

        assert!(outcome.unwrap_err().to_string().contains("olx-tracker login"));
        assert!(!fake::methods(&calls).contains(&"Input.insertText"));
    }

    #[tokio::test]
    async fn test_send_not_taken_is_an_error() {
        let (outcome, _) = run(&[], true, true).await;

        assert!(outcome.unwrap_err().to_string().contains("did not take the message"));
    }

    #[test]
    fn test_validate_ad_url() {
        let ok = "https://www.olx.pt/d/anuncio/playstation-5-slim-IDJLcDR.html?reason=search";
        assert_eq!(validate_ad_url(ok).unwrap().as_str(), ok);
        assert!(validate_ad_url("https://olx.pl/d/oferta/rower-CID767.html").is_ok());
        for bad in [
            "http://www.olx.pt/d/anuncio/x",
            "https://www.olx.pt/",
            "https://www.olx.pt.evil.com/d/anuncio/x",
            "https://evil.com/d/anuncio/x",
            "https://www.olx.com/d/anuncio/x",
            "not a url",
        ] {
            assert!(validate_ad_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn test_validate_text() {
        assert_eq!(validate_text("  Olá\n").unwrap(), "Olá");
        assert!(validate_text(" \n ").is_err());
        assert!(validate_text(&"a".repeat(MAX_MESSAGE_CHARS + 1)).is_err());
    }

    #[test]
    fn test_js_quotes_safely() {
        assert_eq!(js(r#"it's "quoted" \ </script>"#), r#""it's \"quoted\" \\ </script>""#);
    }
}
