-- Migration 7. Keep insertion order private. A message id reveals neither
-- the global sequence nor how many blocked messages a page skipped.
CREATE TABLE channel_messages (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE CHECK(length(id)=36),
    channel TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author TEXT NOT NULL REFERENCES identities(code),
    signer TEXT NOT NULL CHECK(length(signer)=13),
    nonce TEXT NOT NULL CHECK(length(nonce)=36),
    body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) BETWEEN 1 AND 1500),
    sent_at INTEGER NOT NULL CHECK(sent_at>=0),
    UNIQUE(channel,author,nonce)
) STRICT;
CREATE INDEX channel_history ON channel_messages(channel,sequence);
CREATE INDEX channel_author ON channel_messages(author);

-- Leaving retires device grants as before. Keep the author's full key pin
-- while retained text still identifies them by their short friend code.
DROP VIEW unused_identities;
CREATE VIEW unused_identities AS
    SELECT code FROM identities i
    WHERE NOT EXISTS (SELECT 1 FROM members WHERE code=i.code)
      AND NOT EXISTS (SELECT 1 FROM bans WHERE code=i.code)
      AND NOT EXISTS (SELECT 1 FROM blocks WHERE account=i.code)
      AND NOT EXISTS (SELECT 1 FROM channel_messages WHERE author=i.code);
CREATE TRIGGER forget_author AFTER DELETE ON channel_messages
BEGIN
    DELETE FROM identities WHERE code=OLD.author
        AND code IN (SELECT code FROM unused_identities WHERE code=OLD.author);
END;
PRAGMA user_version = 7;
