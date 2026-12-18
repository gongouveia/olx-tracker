use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::Utc;

use olx_tracker::Database;
use olx_tracker::auth::CredentialStore;
use olx_tracker::chat::{validate_ad_url, validate_text};
use olx_tracker::outbox::{
    Confirmed, Delivery, MESSAGE_SPACING, Progress, SystemClock, ad_key, countdown, send_in_turn,
};
use olx_tracker::server::sender::BrowserSender;

use super::login::{NO_BROWSER, browser_profile};

const FIELD_SEPARATOR: char = '\t';
const COMMENT_PREFIX: char = '#';
const UNPAIRED: &str = "Give each ad link its message: message <url> <text> [<url> <text> ...]";
const NOTHING_GIVEN: &str = "Give an ad link and a message, or --file with `url<TAB>text` lines";

pub async fn cmd_message(
    store: &CredentialStore,
    db_path: &str,
    pairs: &[String],
    file: Option<&Path>,
    browser: Option<PathBuf>,
) -> Result<()> {
    let mut raw = pairs_from_args(pairs)?;
    if let Some(file) = file {
        let contents = std::fs::read_to_string(file)
            .with_context(|| format!("Failed to read {}", file.display()))?;
        raw.extend(pairs_from_file(&contents)?);
    }
    if raw.is_empty() {
        bail!(NOTHING_GIVEN);
    }
    let messages = validate_all(&raw)?;
    let browser =
        browser.or_else(olx_tracker::browser::find_browser).ok_or_else(|| anyhow!(NO_BROWSER))?;

    let db = Database::open(db_path)?;
    let now = Utc::now().naive_utc();
    let mut fresh = Vec::with_capacity(messages.len());
    for message in dedupe(messages) {
        if db.message_sent_to(&ad_key(&message.ad_url), now)? {
            println!("Skipping {}: a message already went to this ad.", message.ad_url);
        } else {
            fresh.push(message);
        }
    }
    drop(db);

    let confirmed = confirm_each(fresh, ask_to_send)?;
    if confirmed.is_empty() {
        println!("Nothing to send. Nothing went to any seller.");
        return Ok(());
    }
    println!(
        "\nSending {} message(s), at most one every {} minutes. Press Ctrl+C to stop: nothing \
         else is sent after that.",
        confirmed.len(),
        MESSAGE_SPACING.as_secs() / 60
    );

    let sender = BrowserSender::new(browser, browser_profile(store));
    let mut progress = Printer { messages: &confirmed };
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let deliveries =
        send_in_turn(Path::new(db_path), &SystemClock, &sender, &confirmed, &mut progress, stop)
            .await;

    let not_sent = summary(&confirmed, &deliveries);
    if not_sent > 0 {
        bail!("{not_sent} of {} message(s) not sent", confirmed.len());
    }
    Ok(())
}

/// `url text url text ...` from the command line
fn pairs_from_args(args: &[String]) -> Result<Vec<(String, String)>> {
    if args.len() % 2 != 0 {
        bail!(UNPAIRED);
    }
    Ok(args.chunks_exact(2).map(|pair| (pair[0].clone(), pair[1].clone())).collect())
}

/// `url<TAB>text` lines; blank lines and `#` comments are skipped
fn pairs_from_file(contents: &str) -> Result<Vec<(String, String)>> {
    contents
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            !line.trim().is_empty() && !line.trim_start().starts_with(COMMENT_PREFIX)
        })
        .map(|(index, line)| {
            line.split_once(FIELD_SEPARATOR)
                .map(|(url, text)| (url.trim().to_string(), text.to_string()))
                .ok_or_else(|| anyhow!("Line {}: expected `url<TAB>text`", index + 1))
        })
        .collect()
}

/// Every link and text is checked before anything is asked or sent
fn validate_all(raw: &[(String, String)]) -> Result<Vec<Confirmed>> {
    raw.iter()
        .map(|(url, text)| {
            let ad_url = validate_ad_url(url)?;
            let text = validate_text(text).with_context(|| format!("Message for {url}"))?;
            Ok(Confirmed { ad_url, text: text.to_string() })
        })
        .collect()
}

/// One message per ad: later ones for the same ad are dropped with a warning
fn dedupe(messages: Vec<Confirmed>) -> Vec<Confirmed> {
    let mut seen = HashSet::new();
    messages
        .into_iter()
        .filter(|message| {
            let first = seen.insert(ad_key(&message.ad_url));
            if !first {
                println!("Skipping a second message for {}: one message per ad.", message.ad_url);
            }
            first
        })
        .collect()
}

/// Shows each message and keeps only the ones the user says yes to, all before anything is sent
fn confirm_each(
    messages: Vec<Confirmed>,
    mut ask: impl FnMut(usize, usize, &Confirmed) -> Result<bool>,
) -> Result<Vec<Confirmed>> {
    let total = messages.len();
    let mut confirmed = Vec::with_capacity(total);
    for (index, message) in messages.into_iter().enumerate() {
        if ask(index + 1, total, &message)? {
            confirmed.push(message);
        }
    }
    Ok(confirmed)
}

fn ask_to_send(number: usize, total: usize, message: &Confirmed) -> Result<bool> {
    println!("\n[{number}/{total}] {}\n\n    {}\n", message.ad_url, message.text);
    print!("Send it to the seller? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).context("Failed to read the answer")?;
    Ok(is_yes(&answer))
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes" | "s" | "sim")
}

struct Printer<'a> {
    messages: &'a [Confirmed],
}

impl Progress for Printer<'_> {
    fn waiting(&mut self, _index: usize, left: Duration) {
        print!("\rNext message in {}…   ", countdown(left));
        let _ = std::io::stdout().flush();
    }

    fn sending(&mut self, index: usize) {
        println!(
            "\r[{}/{}] Sending to {}",
            index + 1,
            self.messages.len(),
            self.messages[index].ad_url
        );
    }

    fn done(&mut self, index: usize, delivery: &Delivery) {
        let number = index + 1;
        match delivery {
            Delivery::Sent => println!("[{number}] Sent."),
            Delivery::AlreadySent => {
                println!("[{number}] Not sent: a message already went to this ad.");
            }
            Delivery::Failed(reason) => println!("\r[{number}] Failed: {reason}"),
            Delivery::NotSent => println!("\r[{number}] Not sent: stopped before its turn."),
        }
    }
}

/// Prints what went and what did not; returns how many did not go
fn summary(messages: &[Confirmed], deliveries: &[Delivery]) -> usize {
    let sent = deliveries.iter().filter(|delivery| **delivery == Delivery::Sent).count();
    println!("\nSent {sent} of {}.", messages.len());
    for (message, delivery) in messages.iter().zip(deliveries) {
        match delivery {
            Delivery::Sent => {}
            Delivery::AlreadySent => println!("  Not sent (already messaged): {}", message.ad_url),
            Delivery::Failed(reason) => println!("  Failed: {} ({reason})", message.ad_url),
            Delivery::NotSent => println!("  Not sent: {}", message.ad_url),
        }
    }
    messages.len() - sent
}

#[cfg(test)]
mod tests {
    use super::*;

    const AD: &str = "https://www.olx.pt/d/anuncio/tv-ID1.html";
    const OTHER_AD: &str = "https://www.olx.pt/d/anuncio/tv-ID2.html";

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn test_is_yes() {
        for yes in ["y", "Y\n", " yes ", "s", "Sim"] {
            assert!(is_yes(yes), "{yes:?}");
        }
        for no in ["", "\n", "n", "no", "nao", "yep"] {
            assert!(!is_yes(no), "{no:?}");
        }
    }

    #[test]
    fn test_args_pair_each_link_with_its_text() {
        let pairs = pairs_from_args(&strings(&[AD, "Olá", OTHER_AD, "Boa tarde"])).unwrap();

        let expected = vec![
            (AD.to_string(), "Olá".to_string()),
            (OTHER_AD.to_string(), "Boa tarde".to_string()),
        ];
        assert_eq!(pairs, expected);
        assert!(pairs_from_args(&strings(&[AD])).unwrap_err().to_string().contains("each ad"));
    }

    #[test]
    fn test_file_lines_are_url_tab_text() {
        let contents =
            format!("# campaign\n\n{AD}\tOlá! Ainda está disponível?\n{OTHER_AD}\tBoa tarde\n");

        let pairs = pairs_from_file(&contents).unwrap();

        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], (AD.to_string(), "Olá! Ainda está disponível?".to_string()));
    }

    #[test]
    fn test_file_line_without_a_tab_names_the_line() {
        let err = pairs_from_file(&format!("{AD}\tOlá\n{OTHER_AD} Olá\n")).unwrap_err();
        assert!(err.to_string().contains("Line 2"), "{err}");
    }

    #[test]
    fn test_validation_rejects_the_whole_batch_before_asking() {
        let raw = vec![
            (AD.to_string(), "Olá".to_string()),
            ("https://evil.com/d/x".to_string(), "Olá".to_string()),
        ];
        let empty = vec![(AD.to_string(), " ".to_string())];

        assert!(validate_all(&raw).unwrap_err().to_string().contains("Not an OLX ad"));
        assert!(format!("{:#}", validate_all(&empty).unwrap_err()).contains("empty"));
    }

    #[test]
    fn test_duplicate_ads_are_dropped() {
        let raw = vec![
            (AD.to_string(), "first".to_string()),
            (OTHER_AD.to_string(), "other".to_string()),
            (format!("{AD}?reason=search"), "second".to_string()),
        ];

        let texts: Vec<String> =
            dedupe(validate_all(&raw).unwrap()).into_iter().map(|m| m.text).collect();

        assert_eq!(texts, ["first", "other"]);
    }

    #[test]
    fn test_only_confirmed_messages_are_kept_and_all_are_asked() {
        let messages = validate_all(&[
            (AD.to_string(), "yes".to_string()),
            (OTHER_AD.to_string(), "no".to_string()),
        ])
        .unwrap();
        let mut asked = Vec::new();

        let confirmed = confirm_each(messages, |number, total, message| {
            asked.push((number, total));
            Ok(message.text == "yes")
        })
        .unwrap();

        assert_eq!(asked, [(1, 2), (2, 2)]);
        assert_eq!(confirmed.len(), 1);
        assert_eq!(confirmed[0].text, "yes");
    }

    #[tokio::test]
    async fn test_rejects_bad_input_before_opening_a_browser() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialStore::new(dir.path().join("credentials.toml"));
        let db = dir.path().join("olx.db").to_string_lossy().to_string();
        let missing = Some(dir.path().join("no-such-browser"));
        let bad = strings(&["https://evil.com/d/x", "hi"]);

        let bad_url = cmd_message(&store, &db, &bad, None, missing.clone()).await;
        let nothing = cmd_message(&store, &db, &[], None, missing).await;

        assert!(bad_url.unwrap_err().to_string().contains("Not an OLX ad"));
        assert!(nothing.unwrap_err().to_string().contains("--file"));
    }

    #[test]
    fn test_summary_counts_what_did_not_go() {
        let messages = validate_all(&[
            (AD.to_string(), "a".to_string()),
            (OTHER_AD.to_string(), "b".to_string()),
        ])
        .unwrap();

        let not_sent = summary(&messages, &[Delivery::Sent, Delivery::NotSent]);

        assert_eq!(not_sent, 1);
    }
}
