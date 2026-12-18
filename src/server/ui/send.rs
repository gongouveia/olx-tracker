//! The Send button on a draft: sends the draft the user saw to the seller, through the OLX
//! browser window. Pressing Send is the user's OK, so nothing else asks again. Nothing is sent
//! without that press: no automatic sending and no replies. When another message went less than
//! 2 minutes ago (from here or from `message`), the press queues the draft instead, with a
//! countdown and Cancel.

use std::path::PathBuf;
use std::time::Duration;

use axum::{
    extract::{Form, Path, State},
    response::Html,
};

use crate::chat::{validate_ad_url, validate_text};
use crate::db::Database;
use crate::outbox::{MESSAGE_SPACING, ad_key, countdown};
use crate::server::AppState;
use crate::server::queue::{ALREADY_SENT, Entry, NewMessage, State as SendState};

use super::campaigns::{draft_for, load_campaign, load_listing};
use super::forms::SendForm;
use super::views::{self, QueueFragment, QueueItem, QueuedView, SendResultFragment};
use super::{UiError, open_db, render};

const NOT_CONNECTED: &str =
    "OLX is not connected. Run `olx-tracker login`, then press Draft message again.";
const DRAFT_CHANGED: &str = "The draft changed. Draft it again.";
const NOTHING_QUEUED: &str = "Nothing is queued for this listing.";
const CANCELLED: &str = "Cancelled. Nothing was sent.";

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

    let ready_now = {
        let db = open_db(&state)?;
        let now = state.outbox.clock().now();
        if db.message_sent_for(listing_id)? || db.message_sent_to(&ad_key(&ad_url), now)? {
            return refused(ALREADY_SENT);
        }
        !state.outbox.busy() && db.message_wait(now)?.is_none()
    };
    let message = NewMessage { campaign_id: id, listing_id, ad_url, text };
    let entry = state.outbox.push(PathBuf::from(&state.db_path), state.sender.clone(), message);
    // With the slot free, the press waits for the send, as before the queue existed
    if ready_now {
        state.outbox.settled(entry).await;
    }
    status_fragment(&state, id, listing_id)
}

/// The send status of a listing's message; a queued one refreshes itself until it settles
pub async fn status(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    status_fragment(&state, id, listing_id)
}

pub async fn cancel(
    State(state): State<AppState>,
    Path((id, listing_id)): Path<(i64, i64)>,
) -> Result<Html<String>, UiError> {
    if let Some(entry) = state.outbox.latest_for(listing_id) {
        state.outbox.cancel(entry.id);
    }
    status_fragment(&state, id, listing_id)
}

/// Every message waiting to go, with its countdown and Cancel
pub async fn queue(State(state): State<AppState>) -> Result<Html<String>, UiError> {
    queue_fragment(&state)
}

pub async fn cancel_queued(
    State(state): State<AppState>,
    Path(entry_id): Path<u64>,
) -> Result<Html<String>, UiError> {
    state.outbox.cancel(entry_id);
    queue_fragment(&state)
}

fn refused(message: &str) -> Result<Html<String>, UiError> {
    render(&SendResultFragment { sent_at: None, message: message.to_string(), queued: None })
}

fn status_fragment(state: &AppState, id: i64, listing_id: i64) -> Result<Html<String>, UiError> {
    let Some(entry) = state.outbox.latest_for(listing_id) else {
        return refused(NOTHING_QUEUED);
    };
    match entry.state {
        SendState::Queued | SendState::Sending => {
            let wait = waits(state)?
                .into_iter()
                .find_map(|(queued, wait)| (queued.id == entry.id).then_some(wait))
                .flatten();
            let base = format!("/campaigns/{id}/listings/{listing_id}/send");
            let queued = QueuedView {
                wait: wait.map(countdown).unwrap_or_default(),
                sending: wait.is_none(),
                cancel_url: format!("{base}/cancel"),
                status_url: base,
            };
            render(&SendResultFragment {
                sent_at: None,
                message: String::new(),
                queued: Some(queued),
            })
        }
        SendState::Sent { at, note } => {
            render(&SendResultFragment { sent_at: Some(at), message: note, queued: None })
        }
        SendState::Failed(reason) if reason == ALREADY_SENT => refused(ALREADY_SENT),
        SendState::Failed(reason) => refused(&format!("Not sent: {reason}")),
        SendState::Cancelled => refused(CANCELLED),
    }
}

fn queue_fragment(state: &AppState) -> Result<Html<String>, UiError> {
    let db = open_db(state)?;
    let items = waits(state)?
        .into_iter()
        .map(|(entry, wait)| {
            let title = db
                .get_listing(entry.listing_id)?
                .map_or_else(|| entry.ad_url.to_string(), |l| l.title);
            Ok(QueueItem {
                title,
                campaign_url: format!("/campaigns/{}", entry.campaign_id),
                wait: wait.map(countdown).unwrap_or_default(),
                sending: wait.is_none(),
                cancel_url: format!("/queue/{}/cancel", entry.id),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    render(&QueueFragment { items })
}

/// Each active entry with roughly how long until it goes (`None`: going now). The first waits
/// out the shared spacing, each one after it another [`MESSAGE_SPACING`].
fn waits(state: &AppState) -> anyhow::Result<Vec<(Entry, Option<Duration>)>> {
    let db = Database::open(&state.db_path)?;
    let mut next = db.message_wait(state.outbox.clock().now())?.unwrap_or_default();
    Ok(state
        .outbox
        .active()
        .into_iter()
        .map(|entry| {
            if entry.state == SendState::Sending {
                return (entry, None);
            }
            let wait = next;
            next += MESSAGE_SPACING;
            (entry, Some(wait))
        })
        .collect())
}
