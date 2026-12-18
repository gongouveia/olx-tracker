//! The UI's send queue: drafts the user pressed Send on, waiting their turn.
//!
//! The spacing is shared with `message` (see [`crate::outbox`]). Each entry is one press on one
//! draft the user saw, so nothing enters it on its own. It lives in memory: when `serve` stops,
//! queued messages are not sent.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::Local;
use reqwest::Url;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::campaign::EventKind;
use crate::db::Database;
use crate::outbox::{Clock, SystemClock, Turn, claim_turn, record_end, send_claimed};
use crate::server::sender::MessageSender;

const SENT_TIME_FORMAT: &str = "%H:%M";
/// Finished entries kept so their result can still be shown
const KEEP_FINISHED: usize = 50;
pub const ALREADY_SENT: &str = "Already sent. Only one message per listing goes from here.";
const NOT_RECORDED: &str = "It could not be recorded, so do not send it again for this listing. \
                            The server log has the details.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Queued,
    Sending,
    /// Local time it went, and a note when it could not be recorded
    Sent {
        at: String,
        note: String,
    },
    Failed(String),
    Cancelled,
}

impl State {
    const fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Sending)
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: u64,
    pub campaign_id: i64,
    pub listing_id: i64,
    pub ad_url: Url,
    pub text: String,
    pub state: State,
}

/// One press on Send: the draft text exactly as the user saw it
#[derive(Debug, Clone)]
pub struct NewMessage {
    pub campaign_id: i64,
    pub listing_id: i64,
    pub ad_url: Url,
    pub text: String,
}

#[derive(Default)]
struct Inner {
    entries: Vec<Entry>,
    next_id: u64,
    /// Whether a worker task is sending the queue; changed only with `entries` locked
    running: bool,
}

pub struct SendQueue {
    clock: Arc<dyn Clock>,
    inner: Mutex<Inner>,
    changed: Notify,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for SendQueue {
    fn default() -> Self {
        Self::new(Arc::new(SystemClock))
    }
}

impl SendQueue {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, inner: Mutex::default(), changed: Notify::new(), worker: Mutex::default() }
    }

    pub fn clock(&self) -> &dyn Clock {
        self.clock.as_ref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, id: u64, state: State) {
        if let Some(entry) = self.lock().entries.iter_mut().find(|entry| entry.id == id) {
            entry.state = state;
        }
        self.changed.notify_waiters();
    }

    /// Whether any message is queued or being sent
    pub fn busy(&self) -> bool {
        self.lock().entries.iter().any(|entry| entry.state.is_active())
    }

    /// Queued and sending entries, in the order they go
    pub fn active(&self) -> Vec<Entry> {
        self.lock().entries.iter().filter(|entry| entry.state.is_active()).cloned().collect()
    }

    /// The latest entry for a listing, active or finished
    pub fn latest_for(&self, listing_id: i64) -> Option<Entry> {
        self.lock().entries.iter().rev().find(|entry| entry.listing_id == listing_id).cloned()
    }

    /// Queues a message and makes sure a worker is sending the queue. A listing already in the
    /// queue keeps its place and its text.
    pub fn push(
        self: &Arc<Self>,
        db_path: PathBuf,
        sender: Arc<dyn MessageSender>,
        new: NewMessage,
    ) -> u64 {
        let NewMessage { campaign_id, listing_id, ad_url, text } = new;
        let mut inner = self.lock();
        if let Some(entry) = inner
            .entries
            .iter()
            .find(|entry| entry.listing_id == listing_id && entry.state.is_active())
        {
            return entry.id;
        }
        inner.next_id += 1;
        let id = inner.next_id;
        inner.entries.push(Entry {
            id,
            campaign_id,
            listing_id,
            ad_url,
            text,
            state: State::Queued,
        });
        prune(&mut inner.entries);
        let start = !inner.running;
        inner.running = true;
        drop(inner);
        if start {
            let queue = Arc::clone(self);
            let handle = tokio::spawn(async move { queue.run(db_path, sender).await });
            *self.worker.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
        }
        id
    }

    /// Cancels a queued message. One already being sent cannot be called back.
    pub fn cancel(&self, id: u64) -> bool {
        let cancelled = self
            .lock()
            .entries
            .iter_mut()
            .find(|entry| entry.id == id && entry.state == State::Queued)
            .map(|entry| entry.state = State::Cancelled)
            .is_some();
        self.changed.notify_waiters();
        cancelled
    }

    /// Waits until the entry is sent, failed or cancelled, and returns it
    pub async fn settled(&self, id: u64) -> Option<Entry> {
        loop {
            let changed = self.changed.notified();
            let entry = self.lock().entries.iter().find(|entry| entry.id == id).cloned()?;
            if !entry.state.is_active() {
                return Some(entry);
            }
            changed.await;
        }
    }

    /// Sends queued entries in order until none is left
    async fn run(&self, db_path: PathBuf, sender: Arc<dyn MessageSender>) {
        while let Some(entry) = self.next_queued() {
            self.deliver(&db_path, sender.as_ref(), &entry).await;
        }
    }

    /// The next queued entry; with none left the worker stops, decided under the same lock
    /// `push` checks
    fn next_queued(&self) -> Option<Entry> {
        let mut inner = self.lock();
        let next = inner.entries.iter().find(|entry| entry.state == State::Queued).cloned();
        if next.is_none() {
            inner.running = false;
        }
        next
    }

    fn still_queued(&self, id: u64) -> bool {
        self.lock().entries.iter().any(|entry| entry.id == id && entry.state == State::Queued)
    }

    /// Moves a queued entry to sending; `false` if it was cancelled meanwhile
    fn start_sending(&self, id: u64) -> bool {
        let started = self
            .lock()
            .entries
            .iter_mut()
            .find(|entry| entry.id == id && entry.state == State::Queued)
            .map(|entry| entry.state = State::Sending)
            .is_some();
        self.changed.notify_waiters();
        started
    }

    async fn deliver(&self, db_path: &std::path::Path, sender: &dyn MessageSender, entry: &Entry) {
        let clock = self.clock.as_ref();
        let turn =
            claim_turn(db_path, clock, &entry.ad_url, Some(entry.listing_id), |_: Duration| {
                self.still_queued(entry.id)
            })
            .await;
        let claim = match turn {
            Ok(Turn::Claimed(claim)) => claim,
            // Cancelled while waiting: the entry already says so
            Ok(Turn::Stopped) => return,
            Ok(Turn::AlreadySent) => {
                self.update(entry.id, State::Failed(ALREADY_SENT.into()));
                return;
            }
            Err(err) => {
                tracing::error!("Could not check the message spacing: {err:?}");
                self.update(entry.id, State::Failed(format!("{err:#}")));
                return;
            }
        };
        if !self.start_sending(entry.id) {
            record_end(db_path, clock, claim, false);
            return;
        }
        let sent = send_claimed(db_path, clock, sender, claim, &entry.ad_url, &entry.text).await;
        let state = match sent {
            Ok(()) => State::Sent {
                at: Local::now().format(SENT_TIME_FORMAT).to_string(),
                note: record_event(db_path, entry),
            },
            Err(err) => {
                tracing::warn!(
                    "Sending a message for listing {} failed: {err:#}",
                    entry.listing_id
                );
                State::Failed(format!("{err:#}"))
            }
        };
        self.update(entry.id, state);
    }

    /// Waits for the worker to finish the queue (tests only)
    #[cfg(test)]
    pub async fn drain(&self) {
        let handle = self.worker.lock().unwrap().take();
        if let Some(handle) = handle {
            handle.await.unwrap();
        }
    }
}

/// Adds the "message sent" line to the campaign history; a note for the user if it failed
fn record_event(db_path: &std::path::Path, entry: &Entry) -> String {
    let recorded = Database::open(db_path).and_then(|db| {
        db.record_campaign_event(
            entry.campaign_id,
            EventKind::MessageSent,
            Some(entry.listing_id),
            None,
        )
    });
    match recorded {
        Ok(()) => String::new(),
        Err(err) => {
            tracing::error!("Could not record the message sent for {}: {err:?}", entry.listing_id);
            NOT_RECORDED.to_string()
        }
    }
}

fn prune(entries: &mut Vec<Entry>) {
    let finished = entries.iter().filter(|entry| !entry.state.is_active()).count();
    let mut drop = finished.saturating_sub(KEEP_FINISHED);
    entries.retain(|entry| {
        if drop > 0 && !entry.state.is_active() {
            drop -= 1;
            return false;
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::MESSAGE_SPACING;
    use crate::outbox::fake::FakeClock;
    use crate::server::sender::fake::FakeSender;

    fn ad(n: i64) -> Url {
        Url::parse(&format!("https://www.olx.pt/d/anuncio/tv-ID{n}.html")).unwrap()
    }

    fn message(n: i64) -> NewMessage {
        NewMessage { campaign_id: 1, listing_id: n, ad_url: ad(n), text: format!("Olá {n}") }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        db_path: PathBuf,
        clock: Arc<FakeClock>,
        sender: Arc<FakeSender>,
        queue: Arc<SendQueue>,
    }

    fn setup(sender: FakeSender) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("olx.db");
        let clock = Arc::new(FakeClock::frozen());
        let queue = Arc::new(SendQueue::new(clock.clone()));
        Setup { _dir: dir, db_path, clock, sender: Arc::new(sender), queue }
    }

    impl Setup {
        fn push(&self, n: i64) -> u64 {
            self.queue.push(self.db_path.clone(), self.sender.clone(), message(n))
        }
    }

    #[tokio::test]
    async fn test_queued_messages_go_in_order_two_minutes_apart() {
        let s = setup(FakeSender::default());
        let first = s.push(1);
        s.queue.settled(first).await;
        let second = s.push(2);
        s.push(3);
        let calls_before = s.sender.calls().len();

        s.clock.advance(MESSAGE_SPACING);
        s.queue.settled(second).await;
        s.clock.advance(MESSAGE_SPACING);
        s.queue.drain().await;

        assert_eq!(calls_before, 1);
        let texts: Vec<String> = s.sender.calls().into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts, ["Olá 1", "Olá 2", "Olá 3"]);
    }

    #[tokio::test]
    async fn test_a_cancelled_message_is_never_sent() {
        let s = setup(FakeSender::default());
        let first = s.push(1);
        s.queue.settled(first).await;
        let second = s.push(2);

        let cancelled = s.queue.cancel(second);
        s.clock.advance(MESSAGE_SPACING);
        s.queue.drain().await;

        assert!(cancelled);
        assert_eq!(s.sender.calls().len(), 1);
        assert_eq!(s.queue.latest_for(2).unwrap().state, State::Cancelled);
    }

    #[tokio::test]
    async fn test_a_failed_send_does_not_stop_the_queue() {
        let s = setup(FakeSender::failing("No chat button on this ad"));
        let first = s.push(1);
        let failed = s.queue.settled(first).await.unwrap();
        s.push(2);

        s.clock.advance(MESSAGE_SPACING);
        s.queue.drain().await;

        assert_eq!(failed.state, State::Failed("No chat button on this ad".to_string()));
        assert_eq!(s.sender.calls().len(), 2);
    }

    #[tokio::test]
    async fn test_pressing_send_twice_queues_one_message() {
        let s = setup(FakeSender::default());
        let first = s.push(1);
        s.queue.settled(first).await;

        let a = s.push(2);
        let b = s.push(2);

        assert_eq!(a, b);
        assert_eq!(s.queue.active().len(), 1);
    }

    #[test]
    fn test_prune_keeps_active_entries_and_the_latest_finished() {
        let make = |id: u64, state: State| Entry {
            id,
            campaign_id: 1,
            listing_id: id as i64,
            ad_url: ad(1),
            text: String::new(),
            state,
        };
        let mut entries: Vec<Entry> = (0..KEEP_FINISHED as u64 + 2)
            .map(|id| make(id, State::Cancelled))
            .chain([make(999, State::Queued)])
            .collect();

        prune(&mut entries);

        assert_eq!(entries.len(), KEEP_FINISHED + 1);
        assert_eq!(entries.first().unwrap().id, 2);
        assert_eq!(entries.last().unwrap().state, State::Queued);
    }
}
