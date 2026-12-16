//! Sends one chat message to a seller from the UI's Send button, through the signed-in OLX
//! browser window that `login` set up. The UI calls it only after the user pressed Send on a
//! draft they could see.

use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use reqwest::Url;

use crate::browser::{find_browser, profile_beside};
use crate::chat::{Outcome, send_message};

/// Same variable as `login --browser` and `message --browser` read
const BROWSER_ENV: &str = "OLX_BROWSER";
const NO_BROWSER: &str = "No Chrome, Edge or Chromium found. Set OLX_BROWSER to its path and \
                          restart serve";

#[async_trait]
pub trait MessageSender: Send + Sync {
    /// Sends `text` in the chat of the ad at `ad_url`; an error means it was not confirmed sent
    async fn send(&self, ad_url: &Url, text: &str) -> Result<()>;
}

/// The real sender: drives the OLX browser window with the profile beside the config file
pub struct BrowserSender {
    profile_dir: PathBuf,
}

impl BrowserSender {
    pub fn beside(config_path: &std::path::Path) -> Self {
        Self { profile_dir: profile_beside(config_path) }
    }
}

#[async_trait]
impl MessageSender for BrowserSender {
    async fn send(&self, ad_url: &Url, text: &str) -> Result<()> {
        let browser = std::env::var_os(BROWSER_ENV)
            .map(PathBuf::from)
            .or_else(find_browser)
            .ok_or_else(|| anyhow!(NO_BROWSER))?;
        // Pressing Send in the UI was the user's confirmation, so the window does not ask again
        match send_message(&browser, &self.profile_dir, ad_url, text, || Ok(true)).await? {
            Outcome::Sent => Ok(()),
            Outcome::Cancelled => bail!("The message was not sent"),
        }
    }
}

#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use super::{MessageSender, Result, Url, async_trait, bail};

    /// Records every call; fails with `error` when it is set. Never opens a browser.
    #[derive(Default)]
    pub struct FakeSender {
        pub error: Option<&'static str>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl FakeSender {
        pub fn failing(error: &'static str) -> Self {
            Self { error: Some(error), calls: Mutex::default() }
        }

        /// `(ad URL, text)` of each call, in order
        pub fn calls(&self) -> Vec<(String, String)> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl MessageSender for FakeSender {
        async fn send(&self, ad_url: &Url, text: &str) -> Result<()> {
            self.calls.lock().unwrap().push((ad_url.to_string(), text.to_string()));
            if let Some(error) = self.error {
                bail!("{error}");
            }
            Ok(())
        }
    }
}
