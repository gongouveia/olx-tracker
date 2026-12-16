//! The Send button on a draft: sends the draft the user saw to the seller, through the OLX
//! browser window. Pressing Send is the user's OK, so nothing else asks again. Nothing is sent
//! without that press: no automatic sending and no replies.

use std::time::Duration;

use axum::{
    extract::{Form, Path, State},
    response::Html,
};
use chrono::{Local, NaiveDateTime, Utc};

use crate::campaign::EventKind;
use crate::chat::{validate_ad_url, validate_text};
use crate::db::Database;
use crate::server::AppState;

use super::campaigns::{draft_for, load_campaign, load_listing};
use super::forms::SendForm;
use super::views::{self, SendResultFragment};
use super::{UiError, open_db, render};

/// At most one message every 2 minutes across the app (#16 will queue the rest)
const MESSAGE_SPACING_SECS: i64 = 120;
/// Generous: each browser step waits up to 30 s, and opening the window takes a few more
const SEND_TIMEOUT: Duration = Duration::from_secs(180);
const SECONDS_PER_MINUTE: i64 = 60;
const EVENT_TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const SENT_TIME_FORMAT: &str = "%H:%M";
const NOT_CONNECTED: &str =
    "OLX is not connected. Run `olx-tracker login`, then press Draft message again.";
const DRAFT_CHANGED: &str = "The draft changed. Draft it again.";
const ALREADY_SENT: &str = "Already sent. Only one message per listing goes from here.";
const SEND_BUSY: &str = "Another message is being sent. Wait for it to finish.";
const NOT_RECORDED: &str = "It could not be recorded, so do not send it again for this listing. \
                            The server log has the details.";

pub async fn send(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
    Form(form): Form<SendForm>,
) -> Result<Html<String>, UiError> {
    let (ad_url, text) = {
        let db = open_db(&state)?;
        let campaign = load_campaign(&db, id)?;
        let listing = load_listing(&db, &campaign, listing_id)?;
        if !views::olx_connected(&state)? {
            return refused(NOT_CONNECTED);
        }
        let url = listing.url.clone();
        let expected = match draft_for(&state, &db, &campaign, listing)? {
            Ok(draft) => draft.full_text(),
            Err(message) => return refused(message),
        };
        // Browsers may submit a textarea's line breaks as CRLF
        if form.text.replace("\r\n", "\n") != expected {
            return refused(DRAFT_CHANGED);
        }
        let ad_url = match validate_ad_url(&url) {
            Ok(ad_url) => ad_url,
            Err(err) => return refused(&err.to_string()),
        };
        (ad_url, validate_text(&expected)?.to_string())
    };

    let Ok(_sending) = state.send_lock.try_lock() else {
        return refused(SEND_BUSY);
    };
    {
        let db = open_db(&state)?;
        if db.message_sent_for(listing_id)? {
            return refused(ALREADY_SENT);
        }
        let last = db.last_message_sent_at()?;
        if let Some(left) = seconds_left(last.as_deref(), Utc::now().naive_utc())? {
            return refused(&format!("Next message allowed in {}", countdown(left)));
        }
    }

    match tokio::time::timeout(SEND_TIMEOUT, state.sender.send(&ad_url, &text)).await {
        Err(_) => {
            tracing::warn!("Sending a message for listing {listing_id} timed out");
            refused(&format!(
                "Sending took longer than {} s and was stopped. Check the chat on OLX before trying \
             again: it may have gone through.",
                SEND_TIMEOUT.as_secs()
            ))
        }
        Ok(Err(err)) => {
            tracing::warn!("Sending a message for listing {listing_id} failed: {err:#}");
            refused(&format!("Not sent: {err:#}"))
        }
        Ok(Ok(())) => {
            let recorded = Database::open(&state.db_path).and_then(|db| {
                db.record_campaign_event(id, EventKind::MessageSent, Some(listing_id), None)
            });
            let message = match recorded {
                Ok(()) => String::new(),
                Err(err) => {
                    tracing::error!("Could not record the message sent for {listing_id}: {err:?}");
                    NOT_RECORDED.to_string()
                }
            };
            let sent_at = Local::now().format(SENT_TIME_FORMAT).to_string();
            render(&SendResultFragment { sent_at: Some(sent_at), message })
        }
    }
}

fn refused(message: &str) -> Result<Html<String>, UiError> {
    render(&SendResultFragment { sent_at: None, message: message.to_string() })
}

/// Seconds until the next message may go, or `None` when it may go now
fn seconds_left(last_sent: Option<&str>, now: NaiveDateTime) -> anyhow::Result<Option<i64>> {
    let Some(last_sent) = last_sent else {
        return Ok(None);
    };
    let last_sent = NaiveDateTime::parse_from_str(last_sent, EVENT_TIME_FORMAT)?;
    let left = MESSAGE_SPACING_SECS - (now - last_sent).num_seconds();
    Ok((left > 0).then_some(left))
}

fn countdown(seconds: i64) -> String {
    format!("{}:{:02}", seconds / SECONDS_PER_MINUTE, seconds % SECONDS_PER_MINUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(raw: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(raw, EVENT_TIME_FORMAT).unwrap()
    }

    #[test]
    fn test_seconds_left_counts_down_from_the_last_message() {
        let now = at("2026-12-16 10:01:15");
        assert_eq!(seconds_left(None, now).unwrap(), None);
        assert_eq!(seconds_left(Some("2026-12-16 10:01:15"), now).unwrap(), Some(120));
        assert_eq!(seconds_left(Some("2026-12-16 10:00:00"), now).unwrap(), Some(45));
        assert_eq!(seconds_left(Some("2026-12-16 09:59:15"), now).unwrap(), None);
        assert_eq!(seconds_left(Some("2026-12-16 09:00:00"), now).unwrap(), None);
    }

    #[test]
    fn test_seconds_left_rejects_an_unreadable_time() {
        assert!(seconds_left(Some("yesterday"), at("2026-12-16 10:00:00")).is_err());
    }

    #[test]
    fn test_countdown_is_minutes_and_seconds() {
        assert_eq!(countdown(120), "2:00");
        assert_eq!(countdown(65), "1:05");
        assert_eq!(countdown(9), "0:09");
    }
}
