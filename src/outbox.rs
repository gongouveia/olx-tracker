//! Pacing for messages to sellers, shared by `message` and the UI's Send button.
//!
//! At most one message every 2 minutes and one message per ad. The time of each send is kept in
//! `SQLite`, so separate `olx-tracker` processes wait for each other.
//!
//! Nothing here decides to send: callers pass only messages the user confirmed, one by one.

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use chrono::{NaiveDateTime, Utc};
use reqwest::Url;

use crate::browser::WINDOW_CLOSED;
use crate::db::{Claim, Database};
use crate::server::sender::MessageSender;

/// At most one message every 2 minutes, from any process
pub const MESSAGE_SPACING: Duration = Duration::from_secs(120);
/// Generous: each browser step waits up to 30 s, and opening the window takes a few more
pub const SEND_TIMEOUT: Duration = Duration::from_secs(180);
/// A send still marked as going after this long was cut off (its process died), so it no longer
/// holds the slot or the ad
pub const STALE_SENDING: Duration = Duration::from_secs(600);
/// How often a waiting message looks at the slot again (and a countdown is redrawn)
pub const TICK: Duration = Duration::from_secs(1);
/// How send times are stored: UTC, like `SQLite`'s `CURRENT_TIMESTAMP`
pub const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const SECONDS_PER_MINUTE: u64 = 60;

/// The time source for pacing; tests use a fake one instead of real sleeps
#[async_trait]
pub trait Clock: Send + Sync {
    /// Now, in UTC
    fn now(&self) -> NaiveDateTime;
    async fn sleep(&self, duration: Duration);
}

pub struct SystemClock;

#[async_trait]
impl Clock for SystemClock {
    fn now(&self) -> NaiveDateTime {
        Utc::now().naive_utc()
    }

    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

/// What identifies an ad for "one message per ad": the link without query string or fragment
pub fn ad_key(ad_url: &Url) -> String {
    format!("{}://{}{}", ad_url.scheme(), ad_url.host_str().unwrap_or_default(), ad_url.path())
}

/// `1:05` for 65 seconds, rounding part-seconds up
pub fn countdown(left: Duration) -> String {
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", seconds / SECONDS_PER_MINUTE, seconds % SECONDS_PER_MINUTE)
}

/// Whether a send failed because the user closed the browser window
pub fn window_closed(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.to_string() == WINDOW_CLOSED)
}

/// A turn to send: the slot is taken until the send is recorded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Claimed(i64),
    /// A message already went to this ad, from here or from another process
    AlreadySent,
    /// The caller stopped waiting
    Stopped,
}

/// Waits until a message may go to `ad_url` and takes the slot. `waiting` hears the time left on
/// every tick and returns `false` to stop. Dropping the future while it waits leaves nothing
/// behind.
pub async fn claim_turn(
    db_path: &Path,
    clock: &dyn Clock,
    ad_url: &Url,
    listing_id: Option<i64>,
    mut waiting: impl FnMut(Duration) -> bool + Send,
) -> Result<Turn> {
    let key = ad_key(ad_url);
    loop {
        let claim = Database::open(db_path)?.claim_message_slot(&key, listing_id, clock.now())?;
        match claim {
            Claim::Granted(id) => return Ok(Turn::Claimed(id)),
            Claim::AlreadySent => return Ok(Turn::AlreadySent),
            Claim::Wait(left) => {
                if !waiting(left) {
                    return Ok(Turn::Stopped);
                }
                clock.sleep(left.min(TICK)).await;
            }
        }
    }
}

/// Sends a message whose turn was claimed and records whether it went. The next message may go
/// [`MESSAGE_SPACING`] after this one ends, sent or not.
pub async fn send_claimed(
    db_path: &Path,
    clock: &dyn Clock,
    sender: &dyn MessageSender,
    claim: i64,
    ad_url: &Url,
    text: &str,
) -> Result<()> {
    let result =
        tokio::time::timeout(SEND_TIMEOUT, sender.send(ad_url, text)).await.unwrap_or_else(|_| {
            Err(anyhow!(
                "Sending took longer than {} s and was stopped. Check the chat on OLX before \
                 trying again: it may have gone through.",
                SEND_TIMEOUT.as_secs()
            ))
        });
    record_end(db_path, clock, claim, result.is_ok());
    result
}

/// Records how a claimed send ended. If that fails after a send went through, the claim stays
/// "sending", which keeps the ad from getting a second message.
pub fn record_end(db_path: &Path, clock: &dyn Clock, claim: i64, sent: bool) {
    let recorded =
        Database::open(db_path).and_then(|db| db.finish_message_send(claim, sent, clock.now()));
    if let Err(err) = recorded {
        tracing::error!("Could not record how message send {claim} ended (sent: {sent}): {err:?}");
    }
}

/// A message the user confirmed, waiting in a `message` queue
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmed {
    pub ad_url: Url,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    AlreadySent,
    Failed(String),
    /// Stopped (Ctrl+C or a closed window) before its turn: it never left
    NotSent,
}

/// What `message` prints while its queue goes
pub trait Progress: Send {
    fn waiting(&mut self, index: usize, left: Duration);
    fn sending(&mut self, index: usize);
    fn done(&mut self, index: usize, delivery: &Delivery);
}

const STOPPED_WHILE_SENDING: &str =
    "Stopped while sending. Check the chat on OLX: it may have gone through.";

/// Sends confirmed messages in order, each when its turn comes, in the foreground.
///
/// A failure does not hold up the rest. Once `stop` fires, or the user closes the browser window,
/// nothing else is sent and the rest are reported as not sent.
pub async fn send_in_turn(
    db_path: &Path,
    clock: &dyn Clock,
    sender: &dyn MessageSender,
    messages: &[Confirmed],
    progress: &mut dyn Progress,
    stop: impl Future<Output = ()>,
) -> Vec<Delivery> {
    let mut stop = std::pin::pin!(stop);
    let mut stopped = false;
    let mut deliveries = Vec::with_capacity(messages.len());
    for (index, message) in messages.iter().enumerate() {
        let delivery = if stopped {
            Delivery::NotSent
        } else {
            let claimed = tokio::select! {
                turn = claim_turn(db_path, clock, &message.ad_url, None, |left| {
                    progress.waiting(index, left);
                    true
                }) => turn,
                () = &mut stop => {
                    stopped = true;
                    Ok(Turn::Stopped)
                }
            };
            match claimed {
                Ok(Turn::Claimed(claim)) => {
                    progress.sending(index);
                    tokio::select! {
                        sent = send_claimed(db_path, clock, sender, claim, &message.ad_url, &message.text) => match sent {
                            Ok(()) => Delivery::Sent,
                            Err(err) => {
                                stopped = window_closed(&err);
                                Delivery::Failed(format!("{err:#}"))
                            }
                        },
                        () = &mut stop => {
                            stopped = true;
                            record_end(db_path, clock, claim, false);
                            Delivery::Failed(STOPPED_WHILE_SENDING.to_string())
                        }
                    }
                }
                Ok(Turn::AlreadySent) => Delivery::AlreadySent,
                Ok(Turn::Stopped) => Delivery::NotSent,
                Err(err) => Delivery::Failed(format!("{err:#}")),
            }
        };
        progress.done(index, &delivery);
        deliveries.push(delivery);
    }
    deliveries
}

#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use chrono::Timelike;
    use tokio::sync::Notify;

    use super::{Clock, Duration, NaiveDateTime, Utc, async_trait};

    /// A clock that takes no real time. By default a sleep moves it forward at once; a frozen
    /// clock moves only when the test calls [`FakeClock::advance`], and sleeps wait for that.
    pub struct FakeClock {
        now: Mutex<NaiveDateTime>,
        frozen: bool,
        moved: Notify,
    }

    impl Default for FakeClock {
        fn default() -> Self {
            // Whole seconds, like stored send times, so tests can compare exact spans
            let now = Utc::now().naive_utc().with_nanosecond(0).unwrap();
            Self { now: Mutex::new(now), frozen: false, moved: Notify::new() }
        }
    }

    impl FakeClock {
        pub fn frozen() -> Self {
            Self { frozen: true, ..Self::default() }
        }

        pub fn advance(&self, duration: Duration) {
            *self.now.lock().unwrap() += chrono::TimeDelta::from_std(duration).unwrap();
            self.moved.notify_waiters();
        }
    }

    #[async_trait]
    impl Clock for FakeClock {
        fn now(&self) -> NaiveDateTime {
            *self.now.lock().unwrap()
        }

        async fn sleep(&self, duration: Duration) {
            if !self.frozen {
                self.advance(duration);
                tokio::task::yield_now().await;
                return;
            }
            let until = self.now() + chrono::TimeDelta::from_std(duration).unwrap();
            loop {
                let moved = self.moved.notified();
                if self.now() >= until {
                    return;
                }
                moved.await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::fake::FakeClock;
    use super::*;
    use crate::server::sender::fake::FakeSender;

    const AD: &str = "https://www.olx.pt/d/anuncio/tv-ID1.html";
    const OTHER_AD: &str = "https://www.olx.pt/d/anuncio/tv-ID2.html";

    fn url(raw: &str) -> Url {
        Url::parse(raw).unwrap()
    }

    fn db_file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("olx.db");
        (dir, path)
    }

    async fn send_one(
        path: &Path,
        clock: &FakeClock,
        sender: &FakeSender,
        ad: &str,
    ) -> Result<Turn> {
        let turn = claim_turn(path, clock, &url(ad), None, |_| true).await?;
        if let Turn::Claimed(claim) = turn {
            send_claimed(path, clock, sender, claim, &url(ad), "Olá").await?;
        }
        Ok(turn)
    }

    #[test]
    fn test_ad_key_drops_query_and_fragment() {
        let key = ad_key(&url("https://www.olx.pt/d/anuncio/tv-ID1.html?reason=search#top"));
        assert_eq!(key, AD);
    }

    #[test]
    fn test_countdown_is_minutes_and_seconds() {
        assert_eq!(countdown(Duration::from_secs(120)), "2:00");
        assert_eq!(countdown(Duration::from_secs(65)), "1:05");
        assert_eq!(countdown(Duration::from_millis(8_200)), "0:09");
    }

    #[test]
    fn test_window_closed_is_found_in_the_error_chain() {
        let closed = anyhow!(WINDOW_CLOSED).context("Sending failed");
        assert!(window_closed(&closed));
        assert!(!window_closed(&anyhow!("No chat button on this ad")));
    }

    #[tokio::test]
    async fn test_second_message_waits_two_minutes_after_the_first() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        send_one(&path, &clock, &sender, AD).await.unwrap();
        let first_sent = clock.now();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();

        let turn = claim_turn(&path, &clock, &url(OTHER_AD), None, move |left| {
            log.lock().unwrap().push(left);
            true
        })
        .await
        .unwrap();

        assert!(matches!(turn, Turn::Claimed(_)));
        assert_eq!((clock.now() - first_sent).to_std().unwrap(), MESSAGE_SPACING);
        assert_eq!(heard.lock().unwrap().first(), Some(&MESSAGE_SPACING));
    }

    #[tokio::test]
    async fn test_waiting_can_be_stopped_without_taking_the_slot() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        send_one(&path, &clock, &sender, AD).await.unwrap();

        let turn = claim_turn(&path, &clock, &url(OTHER_AD), None, |_| false).await.unwrap();

        assert_eq!(turn, Turn::Stopped);
        assert_eq!(
            Database::open(&path).unwrap().message_wait(clock.now()).unwrap(),
            Some(MESSAGE_SPACING)
        );
    }

    #[tokio::test]
    async fn test_three_messages_take_at_least_four_minutes() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        let start = clock.now();

        for n in 1..=3 {
            send_one(&path, &clock, &sender, &format!("https://www.olx.pt/d/anuncio/a-ID{n}.html"))
                .await
                .unwrap();
        }

        assert_eq!(sender.calls().len(), 3);
        assert!((clock.now() - start).to_std().unwrap() >= MESSAGE_SPACING * 2);
    }

    #[tokio::test]
    async fn test_an_ad_gets_one_message_even_with_another_query_string() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        send_one(&path, &clock, &sender, AD).await.unwrap();

        let again = send_one(&path, &clock, &sender, &format!("{AD}?reason=search")).await;

        assert_eq!(again.unwrap(), Turn::AlreadySent);
        assert_eq!(sender.calls().len(), 1);
    }

    #[tokio::test]
    async fn test_a_failed_send_frees_the_ad_but_still_spaces_the_next() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let failing = FakeSender::failing("No chat button on this ad");
        let failed = send_one(&path, &clock, &failing, AD).await;
        let failed_at = clock.now();

        let retry = send_one(&path, &clock, &FakeSender::default(), AD).await;

        assert!(failed.unwrap_err().to_string().contains("No chat button"));
        assert!(matches!(retry.unwrap(), Turn::Claimed(_)));
        assert_eq!((clock.now() - failed_at).to_std().unwrap(), MESSAGE_SPACING);
    }

    #[tokio::test]
    async fn test_a_send_in_progress_holds_the_slot_until_it_goes_stale() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let started = clock.now();
        let first = claim_turn(&path, &clock, &url(AD), None, |_| true).await.unwrap();

        let second = claim_turn(&path, &clock, &url(OTHER_AD), None, |_| true).await.unwrap();

        assert!(matches!((first, second), (Turn::Claimed(_), Turn::Claimed(_))));
        assert!((clock.now() - started).to_std().unwrap() >= STALE_SENDING);
    }

    #[derive(Default)]
    struct Recorded {
        waits: Vec<(usize, Duration)>,
        done: Vec<Delivery>,
    }

    impl Progress for Recorded {
        fn waiting(&mut self, index: usize, left: Duration) {
            self.waits.push((index, left));
        }

        fn sending(&mut self, _index: usize) {}

        fn done(&mut self, _index: usize, delivery: &Delivery) {
            self.done.push(delivery.clone());
        }
    }

    fn confirmed(n: usize) -> Confirmed {
        Confirmed {
            ad_url: url(&format!("https://www.olx.pt/d/anuncio/a-ID{n}.html")),
            text: format!("Olá {n}"),
        }
    }

    #[tokio::test]
    async fn test_a_queue_of_three_takes_at_least_four_minutes_and_keeps_order() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        let mut progress = Recorded::default();
        let start = clock.now();

        let deliveries = send_in_turn(
            &path,
            &clock,
            &sender,
            &[confirmed(1), confirmed(2), confirmed(3)],
            &mut progress,
            std::future::pending(),
        )
        .await;

        assert_eq!(deliveries, [Delivery::Sent, Delivery::Sent, Delivery::Sent]);
        let texts: Vec<String> = sender.calls().into_iter().map(|(_, text)| text).collect();
        assert_eq!(texts, ["Olá 1", "Olá 2", "Olá 3"]);
        assert!((clock.now() - start).to_std().unwrap() >= MESSAGE_SPACING * 2);
    }

    #[tokio::test]
    async fn test_back_to_back_commands_share_the_spacing() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        send_in_turn(
            &path,
            &clock,
            &sender,
            &[confirmed(1)],
            &mut Recorded::default(),
            std::future::pending(),
        )
        .await;
        let first_done = clock.now();
        let mut second = Recorded::default();

        send_in_turn(&path, &clock, &sender, &[confirmed(2)], &mut second, std::future::pending())
            .await;

        assert_eq!((clock.now() - first_done).to_std().unwrap(), MESSAGE_SPACING);
        assert_eq!(second.waits.first(), Some(&(0, MESSAGE_SPACING)));
    }

    #[tokio::test]
    async fn test_a_failure_does_not_hold_up_the_rest() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::failing("No chat button on this ad");

        let deliveries = send_in_turn(
            &path,
            &clock,
            &sender,
            &[confirmed(1), confirmed(2)],
            &mut Recorded::default(),
            std::future::pending(),
        )
        .await;

        let failed = Delivery::Failed("No chat button on this ad".to_string());
        assert_eq!(deliveries, [failed.clone(), failed]);
        assert_eq!(sender.calls().len(), 2);
    }

    #[tokio::test]
    async fn test_a_closed_window_stops_the_queue() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::failing(WINDOW_CLOSED);

        let deliveries = send_in_turn(
            &path,
            &clock,
            &sender,
            &[confirmed(1), confirmed(2)],
            &mut Recorded::default(),
            std::future::pending(),
        )
        .await;

        assert_eq!(deliveries, [Delivery::Failed(WINDOW_CLOSED.to_string()), Delivery::NotSent]);
        assert_eq!(sender.calls().len(), 1);
    }

    #[tokio::test]
    async fn test_stop_while_waiting_sends_nothing_else() {
        let (_dir, path) = db_file();
        let clock = FakeClock::default();
        let sender = FakeSender::default();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let mut progress = StopOnWait(Some(stop_tx));

        let deliveries = send_in_turn(
            &path,
            &clock,
            &sender,
            &[confirmed(1), confirmed(2), confirmed(3)],
            &mut progress,
            async {
                let _ = stop_rx.await;
            },
        )
        .await;

        assert_eq!(deliveries, [Delivery::Sent, Delivery::NotSent, Delivery::NotSent]);
        assert_eq!(sender.calls().len(), 1);
    }

    /// Presses "Ctrl+C" the first time a message has to wait
    struct StopOnWait(Option<tokio::sync::oneshot::Sender<()>>);

    impl Progress for StopOnWait {
        fn waiting(&mut self, _index: usize, _left: Duration) {
            if let Some(stop) = self.0.take() {
                let _ = stop.send(());
            }
        }

        fn sending(&mut self, _index: usize) {}

        fn done(&mut self, _index: usize, _delivery: &Delivery) {}
    }
}
