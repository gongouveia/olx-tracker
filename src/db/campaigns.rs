use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, Row, params};

use crate::campaign::{CampaignStatus, EventKind, Intent};

use super::queries::{Database, Listing};

const CAMPAIGN_COLUMNS: &str =
    "id, name, product, status, intent, ceiling, place, search_id, created_at";

#[derive(Debug, Clone, PartialEq)]
pub struct Campaign {
    pub id: i64,
    pub name: String,
    pub product: String,
    pub status: CampaignStatus,
    pub intent: Intent,
    pub ceiling: Option<f64>,
    pub place: Option<String>,
    pub search_id: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DismissedListing {
    pub listing_id: i64,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewCampaign {
    pub name: String,
    pub product: String,
    pub status: CampaignStatus,
    pub intent: Intent,
    pub ceiling: Option<f64>,
    pub place: Option<String>,
    pub search_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignEvent {
    pub id: i64,
    pub campaign_id: i64,
    pub kind: EventKind,
    pub listing_id: Option<i64>,
    pub detail: Option<String>,
    pub created_at: String,
}

impl Database {
    pub fn create_campaign(&self, new: &NewCampaign) -> Result<i64> {
        self.conn
            .execute(
                "INSERT INTO campaigns (name, product, status, intent, ceiling, place, search_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    new.name,
                    new.product,
                    new.status.as_str(),
                    new.intent.as_str(),
                    new.ceiling,
                    new.place,
                    new.search_id
                ],
            )
            .context("Failed to create campaign")?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn get_campaign(&self, id: i64) -> Result<Option<Campaign>> {
        self.conn
            .query_row(
                &format!("SELECT {CAMPAIGN_COLUMNS} FROM campaigns WHERE id = ?1"),
                params![id],
                map_campaign,
            )
            .optional()
            .context("Failed to get campaign")
    }

    pub fn list_campaigns(&self) -> Result<Vec<Campaign>> {
        let mut stmt =
            self.conn.prepare(&format!("SELECT {CAMPAIGN_COLUMNS} FROM campaigns ORDER BY id"))?;
        let campaigns = stmt.query_map([], map_campaign)?.collect::<Result<Vec<_>, _>>()?;
        Ok(campaigns)
    }

    pub fn set_campaign_status(&self, id: i64, status: CampaignStatus) -> Result<bool> {
        let rows = self.conn.execute(
            "UPDATE campaigns SET status = ?2 WHERE id = ?1",
            params![id, status.as_str()],
        )?;
        Ok(rows > 0)
    }

    pub fn record_campaign_event(
        &self,
        campaign_id: i64,
        kind: EventKind,
        listing_id: Option<i64>,
        detail: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO campaign_events (campaign_id, kind, listing_id, detail)
                 VALUES (?1, ?2, ?3, ?4)",
                params![campaign_id, kind.as_str(), listing_id, detail],
            )
            .context("Failed to record campaign event")?;
        Ok(())
    }

    pub fn list_campaign_events(&self, campaign_id: i64) -> Result<Vec<CampaignEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, campaign_id, kind, listing_id, detail, created_at
             FROM campaign_events WHERE campaign_id = ?1 ORDER BY id",
        )?;
        let events = stmt
            .query_map(params![campaign_id], |row| {
                Ok(CampaignEvent {
                    id: row.get(0)?,
                    campaign_id: row.get(1)?,
                    kind: parse_column(row, 2, EventKind::parse)?,
                    listing_id: row.get(3)?,
                    detail: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(events)
    }

    /// Hides a listing from every campaign, for good (until it is restored)
    pub fn dismiss_listing(&self, listing: &Listing) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO dismissed_listings (listing_id, title, url) VALUES (?1, ?2, ?3)",
            params![listing.id, listing.title, listing.url],
        )?;
        Ok(())
    }

    pub fn restore_listing(&self, listing_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM dismissed_listings WHERE listing_id = ?1", params![listing_id])?;
        Ok(())
    }

    /// Deleted listings, most recently deleted first
    pub fn dismissed_listings(&self) -> Result<Vec<DismissedListing>> {
        let mut stmt = self.conn.prepare(
            "SELECT listing_id, title, url FROM dismissed_listings
             ORDER BY dismissed_at DESC, listing_id DESC",
        )?;
        let listings = stmt
            .query_map([], |row| {
                Ok(DismissedListing {
                    listing_id: row.get(0)?,
                    title: row.get(1)?,
                    url: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(listings)
    }

    pub fn skipped_listing_ids(&self, campaign_id: i64) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT listing_id FROM campaign_events
             WHERE campaign_id = ?1 AND kind = ?2 AND listing_id IS NOT NULL",
        )?;
        let ids = stmt
            .query_map(params![campaign_id, EventKind::Skipped.as_str()], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Listings a message was sent for, in any campaign
    pub fn sent_listing_ids(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT listing_id FROM campaign_events
             WHERE kind = ?1 AND listing_id IS NOT NULL ORDER BY listing_id",
        )?;
        let ids = stmt
            .query_map(params![EventKind::MessageSent.as_str()], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    pub fn message_sent_for(&self, listing_id: i64) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM campaign_events WHERE kind = ?1 AND listing_id = ?2 LIMIT 1",
                params![EventKind::MessageSent.as_str(), listing_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// When the latest message was sent, in any campaign (`YYYY-MM-DD HH:MM:SS`, UTC)
    pub fn last_message_sent_at(&self) -> Result<Option<String>> {
        let latest: Option<String> = self.conn.query_row(
            "SELECT MAX(created_at) FROM campaign_events WHERE kind = ?1",
            params![EventKind::MessageSent.as_str()],
            |row| row.get(0),
        )?;
        Ok(latest)
    }
}

fn map_campaign(row: &Row) -> rusqlite::Result<Campaign> {
    Ok(Campaign {
        id: row.get(0)?,
        name: row.get(1)?,
        product: row.get(2)?,
        status: parse_column(row, 3, CampaignStatus::parse)?,
        intent: parse_column(row, 4, Intent::parse)?,
        ceiling: row.get(5)?,
        place: row.get(6)?,
        search_id: row.get(7)?,
        created_at: row.get(8)?,
    })
}

fn parse_column<T>(row: &Row, index: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let raw: String = row.get(index)?;
    parse(&raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            format!("unknown value {raw:?}").into(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(db: &Database) -> i64 {
        db.create_search("Search", "xiaomi tv", None, None, None, None, None, None, None).unwrap()
    }

    fn new_campaign(search_id: i64) -> NewCampaign {
        NewCampaign {
            name: "Xiaomi TV".to_string(),
            product: "Xiaomi TV A2 55".to_string(),
            status: CampaignStatus::Running,
            intent: Intent::Discount,
            ceiling: Some(300.0),
            place: Some("Coimbra".to_string()),
            search_id,
        }
    }

    #[test]
    fn test_create_then_get_campaign() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();

        let saved = db.get_campaign(id).unwrap().unwrap();

        let expected = Campaign {
            id,
            name: "Xiaomi TV".to_string(),
            product: "Xiaomi TV A2 55".to_string(),
            status: CampaignStatus::Running,
            intent: Intent::Discount,
            ceiling: Some(300.0),
            place: Some("Coimbra".to_string()),
            search_id,
            created_at: saved.created_at.clone(),
        };
        assert_eq!(saved, expected);
    }

    #[test]
    fn test_get_missing_campaign_is_none() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.get_campaign(7).unwrap(), None);
    }

    #[test]
    fn test_campaign_without_ceiling_or_place() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let new = NewCampaign { ceiling: None, place: None, ..new_campaign(search_id) };
        let id = db.create_campaign(&new).unwrap();

        let saved = db.get_campaign(id).unwrap().unwrap();

        assert_eq!((saved.ceiling, saved.place), (None, None));
    }

    #[test]
    fn test_list_campaigns_in_creation_order() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let first = db.create_campaign(&new_campaign(search_id)).unwrap();
        let second = db
            .create_campaign(&NewCampaign {
                status: CampaignStatus::Draft,
                ..new_campaign(search_id)
            })
            .unwrap();

        let ids: Vec<i64> = db.list_campaigns().unwrap().iter().map(|c| c.id).collect();

        assert_eq!(ids, vec![first, second]);
    }

    #[test]
    fn test_set_status_changes_only_that_campaign() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();

        let updated = db.set_campaign_status(id, CampaignStatus::Paused).unwrap();

        assert!(updated);
        assert_eq!(db.get_campaign(id).unwrap().unwrap().status, CampaignStatus::Paused);
    }

    #[test]
    fn test_set_status_on_missing_campaign_reports_nothing_changed() {
        let db = Database::open_in_memory().unwrap();
        assert!(!db.set_campaign_status(3, CampaignStatus::Done).unwrap());
    }

    #[test]
    fn test_events_are_listed_in_order() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();
        db.record_campaign_event(id, EventKind::Launched, None, None).unwrap();
        db.record_campaign_event(id, EventKind::Skipped, Some(42), None).unwrap();
        db.record_campaign_event(id, EventKind::Paused, None, Some("by hand")).unwrap();

        let kinds: Vec<EventKind> =
            db.list_campaign_events(id).unwrap().iter().map(|e| e.kind).collect();

        assert_eq!(kinds, vec![EventKind::Launched, EventKind::Skipped, EventKind::Paused]);
    }

    #[test]
    fn test_sent_messages_are_found_across_campaigns() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let first = db.create_campaign(&new_campaign(search_id)).unwrap();
        let second = db.create_campaign(&new_campaign(search_id)).unwrap();
        db.record_campaign_event(first, EventKind::MessageSent, Some(7), None).unwrap();
        db.record_campaign_event(second, EventKind::MessageSent, Some(3), None).unwrap();
        db.record_campaign_event(second, EventKind::Skipped, Some(9), None).unwrap();

        assert_eq!(db.sent_listing_ids().unwrap(), vec![3, 7]);
        assert!(db.message_sent_for(7).unwrap());
        assert!(!db.message_sent_for(9).unwrap());
        assert!(db.last_message_sent_at().unwrap().is_some());
    }

    #[test]
    fn test_no_message_sent_yet() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.last_message_sent_at().unwrap(), None);
        assert_eq!(db.sent_listing_ids().unwrap(), Vec::<i64>::new());
    }

    fn sample_listing(id: i64, title: &str) -> Listing {
        Listing {
            id,
            search_id: 1,
            title: title.to_string(),
            price: Some(200.0),
            currency: "EUR".to_string(),
            url: format!("https://www.olx.pt/d/{id}"),
            city: None,
            region: None,
            seller_name: None,
            first_seen_at: "2026-12-16 00:00:00".to_string(),
            last_seen_at: None,
            is_deal: false,
        }
    }

    #[test]
    fn test_every_event_kind_can_be_recorded() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();
        let all = [
            EventKind::Launched,
            EventKind::Paused,
            EventKind::Resumed,
            EventKind::DraftCreated,
            EventKind::Skipped,
            EventKind::Deleted,
            EventKind::MarkedBought,
            EventKind::MessageSent,
        ];
        for kind in all {
            db.record_campaign_event(id, kind, Some(1), None).unwrap();
        }

        let kinds: Vec<EventKind> =
            db.list_campaign_events(id).unwrap().iter().map(|e| e.kind).collect();

        assert_eq!(kinds, all.to_vec());
    }

    #[test]
    fn test_deleting_a_listing_twice_keeps_one_entry() {
        let db = Database::open_in_memory().unwrap();
        let listing = sample_listing(7, "Xiaomi TV");
        db.dismiss_listing(&listing).unwrap();
        db.dismiss_listing(&listing).unwrap();

        assert_eq!(
            db.dismissed_listings().unwrap(),
            vec![DismissedListing {
                listing_id: 7,
                title: "Xiaomi TV".to_string(),
                url: "https://www.olx.pt/d/7".to_string(),
            }]
        );
    }

    #[test]
    fn test_restoring_a_listing_removes_it_from_the_deleted_list() {
        let db = Database::open_in_memory().unwrap();
        db.dismiss_listing(&sample_listing(7, "Xiaomi TV")).unwrap();
        db.restore_listing(7).unwrap();

        assert_eq!(db.dismissed_listings().unwrap(), Vec::<DismissedListing>::new());
    }

    #[test]
    fn test_skipped_listing_ids_ignore_other_events() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();
        db.record_campaign_event(id, EventKind::Skipped, Some(42), None).unwrap();
        db.record_campaign_event(id, EventKind::Skipped, Some(42), None).unwrap();
        db.record_campaign_event(id, EventKind::MarkedBought, Some(9), None).unwrap();

        assert_eq!(db.skipped_listing_ids(id).unwrap(), vec![42]);
    }

    #[test]
    fn test_event_for_missing_campaign_is_an_error() {
        let db = Database::open_in_memory().unwrap();
        let result = db.record_campaign_event(5, EventKind::Launched, None, None);
        assert!(result.is_err());
    }

    #[test]
    fn test_deleting_the_search_removes_its_campaign() {
        let db = Database::open_in_memory().unwrap();
        let search_id = search(&db);
        let id = db.create_campaign(&new_campaign(search_id)).unwrap();

        db.delete_search(search_id).unwrap();

        assert_eq!(db.get_campaign(id).unwrap(), None);
    }
}
