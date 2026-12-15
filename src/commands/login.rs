use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use chrono::Utc;

use olx_tracker::Config;
use olx_tracker::auth::CredentialStore;
use olx_tracker::auth::login::{LoginOptions, PROFILE_DIR, capture_access_token, find_browser};

use super::set::save_token;

pub async fn cmd_login(
    store: &CredentialStore,
    config: &Config,
    browser: Option<PathBuf>,
    timeout_mins: u64,
) -> Result<()> {
    let browser = browser.or_else(find_browser).ok_or_else(|| {
        anyhow!(
            "No Chrome, Edge or Chromium found. Pass --browser <path>, or copy the token from \
             your browser's DevTools and run: olx-tracker set olx.access_token"
        )
    })?;
    let options = LoginOptions {
        browser,
        profile_dir: store.path().parent().unwrap_or_else(|| Path::new("")).join(PROFILE_DIR),
        login_url: format!("{}/myaccount/", config.api.country.site_url()),
        timeout: Duration::from_secs(timeout_mins * 60),
    };

    println!("Opening {} in a separate browser window.", options.login_url);
    println!("Sign in there with your OLX username and password.");
    println!("The window closes by itself once OLX has issued a token (up to {timeout_mins} min).");

    let token = capture_access_token(&options).await?;
    println!("{}", save_token(store, config, &token, Utc::now())?);
    Ok(())
}
