-- Campaigns: a saved goal for one product, backed by a tracked search
CREATE TABLE IF NOT EXISTS campaigns (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    product TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft', 'running', 'paused', 'done')),
    intent TEXT NOT NULL CHECK (intent IN ('discount', 'deal')),
    ceiling REAL,
    place TEXT,
    search_id INTEGER NOT NULL REFERENCES searches(id) ON DELETE CASCADE,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

-- History of a campaign, shown on its page
CREATE TABLE IF NOT EXISTS campaign_events (
    id INTEGER PRIMARY KEY,
    campaign_id INTEGER NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN (
        'launched', 'paused', 'resumed', 'draft_created', 'skipped', 'marked_bought'
    )),
    listing_id INTEGER,
    detail TEXT,
    created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_campaign_events_campaign_id ON campaign_events(campaign_id);
