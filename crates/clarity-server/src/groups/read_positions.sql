-- Migration 8. A position is private to one account and membership.
-- The monotonically increasing insertion sequence outlives pruned rows.
-- Count visible unread rows without fetching message bodies.
DROP INDEX channel_history;
CREATE INDEX channel_history ON channel_messages(channel,sequence,author,signer);

CREATE TABLE channel_reads (
    channel TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    group_id TEXT NOT NULL,
    account TEXT NOT NULL,
    through_sequence INTEGER NOT NULL CHECK(through_sequence >= 0),
    PRIMARY KEY(channel,account),
    FOREIGN KEY(group_id,account) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE INDEX reads_by_membership ON channel_reads(group_id,account);

-- Joining grants retained history, without notifying about pre-join posts.
-- Existing members upgrading from schema 7 start at zero so offline posts
-- remain discoverable. A newly created channel is empty.
CREATE TRIGGER initialize_reads AFTER INSERT ON members
BEGIN
    INSERT INTO channel_reads(channel,group_id,account,through_sequence)
    SELECT c.id,c.group_id,NEW.code,
           (SELECT max(sequence) FROM channel_messages WHERE channel=c.id)
    FROM channels c WHERE c.group_id=NEW.group_id AND c.kind='text'
      AND EXISTS (SELECT 1 FROM channel_messages WHERE channel=c.id);
END;
PRAGMA user_version=8;
