-- One file per post. Expiry keeps only the association to prevent a
-- delayed send from attaching new bytes to an existing message.
CREATE TABLE attachments (
    sequence INTEGER PRIMARY KEY REFERENCES channel_messages(sequence) ON DELETE CASCADE,
    expires INTEGER NOT NULL,
    name TEXT,
    kind TEXT CHECK(kind IN ('png','jpeg','text')),
    payload BLOB CHECK(length(payload) BETWEEN 1 AND 4194304),
    preview BLOB CHECK(length(preview) BETWEEN 1 AND 1048576),
    CHECK((name IS NULL) = (payload IS NULL) AND (kind IS NULL) = (payload IS NULL)),
    CHECK(preview IS NULL OR payload IS NOT NULL)
) STRICT;
CREATE INDEX attachment_expiry ON attachments(expires) WHERE payload IS NOT NULL;
CREATE TRIGGER clear_attachment AFTER UPDATE OF deleted ON channel_messages
WHEN NEW.deleted=1
BEGIN
    DELETE FROM attachments WHERE sequence=NEW.sequence;
END;
PRAGMA user_version=15;
