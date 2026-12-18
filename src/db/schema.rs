use anyhow::Result;
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

/// Returns all migrations in order.
fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("../../migrations/V1__initial_schema.sql")),
        M::up(include_str!("../../migrations/V2__campaigns.sql")),
        M::up(include_str!("../../migrations/V3__dismissed_listings.sql")),
        M::up(include_str!("../../migrations/V4__allow_deleted_event.sql")),
        M::up(include_str!("../../migrations/V5__message_sent_event.sql")),
        M::up(include_str!("../../migrations/V6__message_sends.sql")),
    ])
}

pub fn run_migrations(conn: &mut Connection) -> Result<()> {
    migrations().to_latest(conn)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_migrations_valid() {
        // Validate that migrations are well-formed
        assert!(migrations().validate().is_ok());
    }

    #[test]
    fn test_migrations_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        run_migrations(&mut conn).unwrap();

        // Verify tables exist
        let count: i32 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='searches'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn test_messages_sent_from_the_ui_are_carried_into_message_sends() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrations().to_version(&mut conn, 5).unwrap();
        conn.execute_batch(
            "INSERT INTO searches (id, name, keyword) VALUES (1, 'TV', 'tv');
             INSERT INTO listings (id, search_id, title, currency, url)
             VALUES (7, 1, 'TV', 'EUR', 'https://www.olx.pt/d/anuncio/tv-ID1.html?r=1');
             INSERT INTO campaigns (id, name, product, status, intent, search_id)
             VALUES (1, 'TV', 'TV', 'running', 'discount', 1);
             INSERT INTO campaign_events (campaign_id, kind, listing_id, created_at)
             VALUES (1, 'message_sent', 7, '2026-12-16 10:00:00');",
        )
        .unwrap();

        run_migrations(&mut conn).unwrap();

        let row: (String, i64, String, String) = conn
            .query_row("SELECT ad_url, listing_id, status, at FROM message_sends", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap();
        let expected = (
            "https://www.olx.pt/d/anuncio/tv-ID1.html".to_string(),
            7,
            "sent".to_string(),
            "2026-12-16 10:00:00".to_string(),
        );
        assert_eq!(row, expected);
    }
}
