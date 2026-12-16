-- Allow the 'deleted' event kind (the Delete button). SQLite cannot change a CHECK
-- constraint in place, so the table is rebuilt with its rows kept.
CREATE TABLE campaign_events_new (
    id INTEGER PRIMARY KEY,
    campaign_id INTEGER NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN (
        'launched', 'paused', 'resumed', 'draft_created', 'skipped', 'deleted', 'marked_bought'
    )),
    listing_id INTEGER,
    detail TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

INSERT INTO campaign_events_new (id, campaign_id, kind, listing_id, detail, created_at)
SELECT id, campaign_id, kind, listing_id, detail, created_at FROM campaign_events;

DROP TABLE campaign_events;

ALTER TABLE campaign_events_new RENAME TO campaign_events;

CREATE INDEX IF NOT EXISTS idx_campaign_events_campaign_id ON campaign_events(campaign_id);
