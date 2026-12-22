-- Migration 11. Preferences share the lifetime of the membership's cursor.
ALTER TABLE channel_reads ADD COLUMN notification_mode TEXT NOT NULL DEFAULT 'all'
    CHECK(notification_mode IN ('all','mentions','muted'));

-- Resolve mentions only at write time. A new membership must never inherit
-- old mentions, even when the same friend code rejoins.
CREATE TABLE mentions (
    sequence INTEGER NOT NULL REFERENCES channel_messages(sequence) ON DELETE CASCADE,
    account TEXT NOT NULL,
    group_id TEXT NOT NULL,
    channel TEXT NOT NULL,
    PRIMARY KEY(sequence,account),
    FOREIGN KEY(group_id,account) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE INDEX mentions_by_reader ON mentions(channel,account,sequence);
CREATE INDEX mentions_by_membership ON mentions(group_id,account);
PRAGMA user_version=11;
