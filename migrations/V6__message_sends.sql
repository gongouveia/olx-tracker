-- Every message sent to a seller, from `message` or the UI's Send button. Separate processes
-- read it to keep at most one message every 2 minutes and one message per ad.
-- `at` is when the send started while it is 'sending', then when it ended (UTC).
CREATE TABLE message_sends (
    id INTEGER PRIMARY KEY,
    ad_url TEXT NOT NULL,
    listing_id INTEGER,
    status TEXT NOT NULL CHECK (status IN ('sending', 'sent', 'failed')),
    at TEXT NOT NULL
);

CREATE INDEX idx_message_sends_ad_url ON message_sends(ad_url);
CREATE INDEX idx_message_sends_at ON message_sends(at);

-- Messages the UI sent before this table existed, keyed like new ones (no query string)
INSERT INTO message_sends (ad_url, listing_id, status, at)
SELECT
    CASE WHEN instr(l.url, '?') > 0 THEN substr(l.url, 1, instr(l.url, '?') - 1) ELSE l.url END,
    e.listing_id,
    'sent',
    e.created_at
FROM campaign_events e
JOIN listings l ON l.id = e.listing_id
WHERE e.kind = 'message_sent';
