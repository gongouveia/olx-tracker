use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{NaiveDateTime, TimeDelta, Timelike};
use rusqlite::{OptionalExtension, params};

use crate::outbox::{MESSAGE_SPACING, STALE_SENDING, TIME_FORMAT};

use super::queries::Database;

const SENDING: &str = "sending";
const SENT: &str = "sent";
const FAILED: &str = "failed";

/// The answer to "may a message go to this ad now?"
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// Yes: the slot is taken by this send until [`Database::finish_message_send`]
    Granted(i64),
    /// Not yet: another message went or is going too recently
    Wait(Duration),
    AlreadySent,
}

/// Whole seconds, rounded down: for "now" in comparisons
fn stamp(time: NaiveDateTime) -> String {
    time.format(TIME_FORMAT).to_string()
}

/// Whole seconds, rounded up: for stored send times, so a wait is never cut short by rounding
fn stamp_up(time: NaiveDateTime) -> String {
    let rounded = if time.nanosecond() > 0 {
        time.with_nanosecond(0).unwrap_or(time) + TimeDelta::seconds(1)
    } else {
        time
    };
    stamp(rounded)
}

fn before(now: NaiveDateTime, span: Duration) -> String {
    stamp(now - TimeDelta::from_std(span).unwrap_or(TimeDelta::MAX))
}

impl Database {
    /// Takes the slot for one message to `ad_key` if no message went in the last
    /// [`MESSAGE_SPACING`], none is going now, and none went to that ad. One statement, so two
    /// processes never both get the slot.
    pub fn claim_message_slot(
        &self,
        ad_key: &str,
        listing_id: Option<i64>,
        now: NaiveDateTime,
    ) -> Result<Claim> {
        let stale = before(now, STALE_SENDING);
        let spaced = before(now, MESSAGE_SPACING);
        let inserted = self
            .conn
            .execute(
                "INSERT INTO message_sends (ad_url, listing_id, status, at)
                 SELECT ?1, ?2, ?3, ?4
                 WHERE NOT EXISTS (
                     SELECT 1 FROM message_sends WHERE ad_url = ?1
                     AND (status = ?5 OR (status = ?3 AND at > ?6)))
                 AND NOT EXISTS (
                     SELECT 1 FROM message_sends
                     WHERE (status = ?3 AND at > ?6) OR (status <> ?3 AND at > ?7))",
                params![ad_key, listing_id, SENDING, stamp_up(now), SENT, stale, spaced],
            )
            .context("Failed to claim the message slot")?;
        if inserted > 0 {
            return Ok(Claim::Granted(self.conn.last_insert_rowid()));
        }
        if self.message_sent_to(ad_key, now)? {
            return Ok(Claim::AlreadySent);
        }
        Ok(Claim::Wait(self.message_wait(now)?.unwrap_or(crate::outbox::TICK)))
    }

    pub fn finish_message_send(&self, claim: i64, sent: bool, now: NaiveDateTime) -> Result<()> {
        self.conn
            .execute(
                "UPDATE message_sends SET status = ?2, at = ?3 WHERE id = ?1",
                params![claim, if sent { SENT } else { FAILED }, stamp_up(now)],
            )
            .context("Failed to record the message send")?;
        Ok(())
    }

    /// Whether a message went (or is going) to this ad, from any process
    pub fn message_sent_to(&self, ad_key: &str, now: NaiveDateTime) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM message_sends
                 WHERE ad_url = ?1 AND (status = ?2 OR (status = ?3 AND at > ?4)) LIMIT 1",
                params![ad_key, SENT, SENDING, before(now, STALE_SENDING)],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// How long until the next message may go, or `None` when it may go now. While a message is
    /// going, the full spacing (it restarts when that send ends).
    pub fn message_wait(&self, now: NaiveDateTime) -> Result<Option<Duration>> {
        let (going, last): (i64, Option<String>) = self.conn.query_row(
            "SELECT
                 (SELECT COUNT(*) FROM message_sends WHERE status = ?1 AND at > ?2),
                 (SELECT MAX(at) FROM message_sends WHERE status <> ?1)",
            params![SENDING, before(now, STALE_SENDING)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if going > 0 {
            return Ok(Some(MESSAGE_SPACING));
        }
        let Some(last) = last else {
            return Ok(None);
        };
        let last = NaiveDateTime::parse_from_str(&last, TIME_FORMAT)
            .with_context(|| format!("Unreadable message send time {last:?}"))?;
        let now = now.with_nanosecond(0).unwrap_or(now);
        let elapsed = (now - last).to_std().unwrap_or_default();
        Ok(MESSAGE_SPACING.checked_sub(elapsed).filter(|left| !left.is_zero()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AD: &str = "https://www.olx.pt/d/anuncio/tv-ID1.html";
    const OTHER_AD: &str = "https://www.olx.pt/d/anuncio/tv-ID2.html";

    fn at(raw: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(raw, TIME_FORMAT).unwrap()
    }

    fn granted(claim: Claim) -> i64 {
        match claim {
            Claim::Granted(id) => id,
            other => panic!("expected the slot, got {other:?}"),
        }
    }

    #[test]
    fn test_part_seconds_never_shorten_the_wait() {
        let db = Database::open_in_memory().unwrap();
        let sent = at("2026-12-16 10:00:00") + TimeDelta::milliseconds(900);
        let claim = granted(db.claim_message_slot(AD, None, sent).unwrap());
        db.finish_message_send(claim, true, sent).unwrap();
        let almost = sent + TimeDelta::milliseconds(119_500);

        let wait = db.message_wait(almost).unwrap();
        let claim = db.claim_message_slot(OTHER_AD, None, almost).unwrap();

        assert_eq!(wait, Some(Duration::from_secs(1)));
        assert_eq!(claim, Claim::Wait(Duration::from_secs(1)));
    }

    #[test]
    fn test_first_message_gets_the_slot() {
        let db = Database::open_in_memory().unwrap();
        let now = at("2026-12-16 10:00:00");

        assert_eq!(db.message_wait(now).unwrap(), None);
        assert!(matches!(db.claim_message_slot(AD, Some(7), now).unwrap(), Claim::Granted(_)));
    }

    #[test]
    fn test_the_slot_counts_down_from_when_the_last_send_ended() {
        let db = Database::open_in_memory().unwrap();
        let claim = granted(db.claim_message_slot(AD, None, at("2026-12-16 10:00:00")).unwrap());
        let while_going = db.claim_message_slot(OTHER_AD, None, at("2026-12-16 10:00:30"));
        db.finish_message_send(claim, true, at("2026-12-16 10:01:00")).unwrap();

        let soon = db.claim_message_slot(OTHER_AD, None, at("2026-12-16 10:02:15")).unwrap();
        let later = db.claim_message_slot(OTHER_AD, None, at("2026-12-16 10:03:00")).unwrap();

        assert_eq!(while_going.unwrap(), Claim::Wait(MESSAGE_SPACING));
        assert_eq!(soon, Claim::Wait(Duration::from_secs(45)));
        assert!(matches!(later, Claim::Granted(_)));
    }

    #[test]
    fn test_an_ad_that_got_a_message_never_gets_another() {
        let db = Database::open_in_memory().unwrap();
        let claim = granted(db.claim_message_slot(AD, None, at("2026-12-16 10:00:00")).unwrap());
        db.finish_message_send(claim, true, at("2026-12-16 10:00:20")).unwrap();

        let next_day = db.claim_message_slot(AD, None, at("2026-12-17 10:00:00")).unwrap();

        assert_eq!(next_day, Claim::AlreadySent);
        assert!(db.message_sent_to(AD, at("2026-12-17 10:00:00")).unwrap());
    }

    #[test]
    fn test_a_failed_send_does_not_count_as_sent() {
        let db = Database::open_in_memory().unwrap();
        let claim = granted(db.claim_message_slot(AD, None, at("2026-12-16 10:00:00")).unwrap());
        db.finish_message_send(claim, false, at("2026-12-16 10:00:20")).unwrap();

        let retry = db.claim_message_slot(AD, None, at("2026-12-16 10:02:20")).unwrap();

        assert!(matches!(retry, Claim::Granted(_)));
    }

    #[test]
    fn test_a_send_cut_off_by_a_dead_process_goes_stale() {
        let db = Database::open_in_memory().unwrap();
        granted(db.claim_message_slot(AD, None, at("2026-12-16 10:00:00")).unwrap());

        let much_later = db.claim_message_slot(AD, None, at("2026-12-16 10:10:00")).unwrap();

        assert!(matches!(much_later, Claim::Granted(_)));
    }
}
