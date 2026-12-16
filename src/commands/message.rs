use std::io::{BufRead, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};

use olx_tracker::auth::CredentialStore;
use olx_tracker::chat::{Outcome, send_message, validate_ad_url, validate_text};

use super::login::{NO_BROWSER, browser_profile};

pub async fn cmd_message(
    store: &CredentialStore,
    ad_url: &str,
    text: &str,
    browser: Option<PathBuf>,
) -> Result<()> {
    let ad_url = validate_ad_url(ad_url)?;
    let text = validate_text(text)?;
    let browser =
        browser.or_else(olx_tracker::browser::find_browser).ok_or_else(|| anyhow!(NO_BROWSER))?;

    println!("Opening the ad in the OLX browser window...");
    let outcome =
        send_message(&browser, &browser_profile(store), &ad_url, text, || ask_to_send(text))
            .await?;

    match outcome {
        Outcome::Sent => println!("Sent."),
        Outcome::Cancelled => println!("Not sent. Nothing went to the seller."),
    }
    Ok(())
}

fn ask_to_send(text: &str) -> Result<bool> {
    println!("\nThis message is typed into the chat box of the open window:\n\n    {text}\n");
    print!("Send it to the seller? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).context("Failed to read the answer")?;
    Ok(is_yes(&answer))
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes" | "s" | "sim")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_yes() {
        for yes in ["y", "Y\n", " yes ", "s", "Sim"] {
            assert!(is_yes(yes), "{yes:?}");
        }
        for no in ["", "\n", "n", "no", "nao", "yep"] {
            assert!(!is_yes(no), "{no:?}");
        }
    }

    #[tokio::test]
    async fn test_rejects_bad_input_before_opening_a_browser() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join("credentials.toml"));
        let missing = Some(dir.path().join("no-such-browser"));

        let bad_url = cmd_message(&store, "https://evil.com/d/x", "hi", missing.clone()).await;
        let empty = cmd_message(&store, "https://www.olx.pt/d/anuncio/x", " ", missing).await;

        assert!(bad_url.unwrap_err().to_string().contains("Not an OLX ad"));
        assert!(empty.unwrap_err().to_string().contains("empty"));
    }
}
