-- No copy of the original body or identity. Retain the opaque reference
-- after pruning for nonce replay checks. Resolve it against live history.
ALTER TABLE channel_messages ADD COLUMN reply_id TEXT CHECK(length(reply_id)=36);
ALTER TABLE channel_messages ADD COLUMN reply_revision INTEGER
    CHECK((reply_id IS NULL) = (reply_revision IS NULL) AND reply_revision >= 0);
PRAGMA user_version = 13;
