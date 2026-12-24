-- Migration 17. Preserve the read cursor high-water mark even after pruning.
-- Save dependents before DROP TABLE cascades, keeping foreign keys enabled.
CREATE TEMP TABLE saved_messages AS SELECT * FROM channel_messages;
CREATE TEMP TABLE saved_sequence AS SELECT seq FROM sqlite_sequence WHERE name='channel_messages';
CREATE TEMP TABLE saved_mentions AS SELECT * FROM mentions;
CREATE TEMP TABLE saved_reactions AS SELECT * FROM reactions;
CREATE TEMP TABLE saved_attachments AS SELECT * FROM attachments;
DROP TABLE channel_messages;
CREATE TABLE channel_messages (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE CHECK(length(id)=36),
    channel TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author TEXT NOT NULL REFERENCES identities(code),
    signer TEXT NOT NULL CHECK(length(signer)=13),
    nonce TEXT NOT NULL CHECK(length(nonce)=36),
    body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) BETWEEN 1 AND 3072),
    sent_at INTEGER NOT NULL CHECK(sent_at>=0),
    revision INTEGER NOT NULL DEFAULT 0 CHECK(revision BETWEEN 0 AND 4294967295),
    editor TEXT CHECK(editor IS NULL OR length(editor)=13),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1) AND (deleted=0 OR body='-')),
    reply_id TEXT CHECK(length(reply_id)=36),
    reply_revision INTEGER CHECK((reply_id IS NULL) = (reply_revision IS NULL) AND reply_revision >= 0),
    UNIQUE(channel,author,nonce)
) STRICT;
INSERT INTO channel_messages SELECT * FROM saved_messages;
UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM saved_sequence),0))
    WHERE name='channel_messages';
INSERT INTO mentions SELECT * FROM saved_mentions;
INSERT INTO reactions SELECT * FROM saved_reactions;
INSERT INTO attachments SELECT * FROM saved_attachments;
DROP TABLE saved_messages;
DROP TABLE saved_sequence;
DROP TABLE saved_mentions;
DROP TABLE saved_reactions;
DROP TABLE saved_attachments;
CREATE INDEX channel_history ON channel_messages(channel,sequence,deleted,author,signer,editor);
CREATE INDEX channel_author ON channel_messages(author);
CREATE TRIGGER forget_author AFTER DELETE ON channel_messages
BEGIN
    DELETE FROM identities WHERE code=OLD.author
        AND code IN (SELECT code FROM unused_identities WHERE code=OLD.author);
END;
CREATE TRIGGER clear_reactions AFTER UPDATE OF revision ON channel_messages
WHEN NEW.revision <> OLD.revision
BEGIN
    DELETE FROM reactions WHERE sequence=OLD.sequence;
END;
CREATE TRIGGER clear_attachment AFTER UPDATE OF deleted ON channel_messages
WHEN NEW.deleted=1
BEGIN
    DELETE FROM attachments WHERE sequence=NEW.sequence;
END;
PRAGMA user_version=17;
