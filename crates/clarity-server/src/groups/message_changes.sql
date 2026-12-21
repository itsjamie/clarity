-- Migration 9. Keep a deleted post's nonce and position until normal
-- retention prunes it so that an interrupted send cannot resurrect it.
ALTER TABLE channel_messages ADD COLUMN revision INTEGER NOT NULL DEFAULT 0
    CHECK(revision BETWEEN 0 AND 4294967295);
ALTER TABLE channel_messages ADD COLUMN editor TEXT
    CHECK(editor IS NULL OR length(editor)=13);
ALTER TABLE channel_messages ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0
    CHECK(deleted IN (0,1) AND (deleted=0 OR body='-'));

DROP INDEX channel_history;
CREATE INDEX channel_history ON channel_messages(channel,sequence,deleted,author,signer,editor);
PRAGMA user_version=9;
