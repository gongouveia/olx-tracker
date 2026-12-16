-- Allow the 'message_sent' event kind (the Send button). SQLite cannot change a CHECK
-- constraint in place, so the table is rebuilt with its rows kept.
CREATE TABLE campaign_events_new (
    id INTEGER PRIMARY KEY,
    campaign_id INTEGER NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN (
        'launched', 'paused', 'resumed', 'draft_created', 'skipped', 'deleted',
        'marked_bought', 'message_sent'
    )),
    listing_id INTEGER,
    detail TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

INSERT INTO campaign_events_new (id, campaign_id, kind, listing_id, detail, created_at)
SELECT id, campaign_id, kind, listing_id, detail, created_at FROM campaign_events;

DROP TABLE campaign_events;

ALTER TABLE campaign_events_new RENAME TO campaign_events;

CREATE INDEX idx_campaign_events_campaign_id ON campaign_events(campaign_id);

-- One message per listing, and the spacing between messages, look events up by kind
CREATE INDEX idx_campaign_events_kind_listing ON campaign_events(kind, listing_id);
