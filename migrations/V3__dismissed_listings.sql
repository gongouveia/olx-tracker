-- Listings the user deleted. A deleted listing is hidden from every campaign.
CREATE TABLE dismissed_listings (
    listing_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    url TEXT NOT NULL,
    dismissed_at TEXT NOT NULL DEFAULT (datetime('now'))
);
