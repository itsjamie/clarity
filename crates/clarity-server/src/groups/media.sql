-- Migration 21. Voice messages and videos, in parts of 256 KiB that are
-- written, read and removed one by one. So a large file never keeps the
-- connection that all commands share busy for long.
--
-- expires alone decides what may go. While a file arrives, it is the time
-- at which the upload is given up. A posted file has the lifetime of an
-- attachment. Zero means that nobody may read it any more, and that some
-- of its parts may be gone already.
-- After the parts, the description goes. A post that is still there keeps
-- the empty row, like that of an expired attachment.
CREATE TABLE media (
    -- Never used twice. Late work for an upload that is gone finds nothing.
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The post that shows it. A later script that rebuilds channel_messages
    -- has to save this column, as longer_messages.sql saves attachments.
    sequence INTEGER UNIQUE REFERENCES channel_messages(sequence) ON DELETE SET NULL,
    -- Whose limit it counts for. No reference, or an upload could keep the
    -- identity of somebody who has left.
    account TEXT NOT NULL CHECK(length(account)=13),
    expires INTEGER NOT NULL,
    kind TEXT CHECK(kind IN ('voice','video')),
    name TEXT,
    size INTEGER CHECK(size>0),
    -- The size of the still, which is part 0. Zero without one.
    still INTEGER CHECK(still>=0),
    milliseconds INTEGER CHECK(milliseconds>0),
    width INTEGER CHECK(width>0),
    height INTEGER CHECK(height>0),
    waveform BLOB CHECK(length(waveform) BETWEEN 1 AND 64),
    -- SHA-256 of everything that was sent, to recognize a repeated send.
    digest BLOB CHECK(length(digest)=32),
    CHECK((kind IS NULL)=(size IS NULL) AND (name IS NULL)=(size IS NULL)
        AND (still IS NULL)=(size IS NULL) AND (milliseconds IS NULL)=(size IS NULL)),
    CHECK((width IS NULL)=(height IS NULL)),
    CHECK(sequence IS NULL OR size IS NULL OR digest IS NOT NULL)
) STRICT;
CREATE INDEX media_expiry ON media(expires) WHERE size IS NOT NULL;

-- Without a cascade, so that nothing can remove a whole file in one step.
CREATE TABLE media_parts (
    media INTEGER NOT NULL REFERENCES media(id),
    part INTEGER NOT NULL CHECK(part>=0),
    bytes BLOB NOT NULL CHECK(length(bytes) BETWEEN 1 AND 262144),
    PRIMARY KEY(media,part)
) STRICT;

CREATE TRIGGER clear_media AFTER UPDATE OF deleted ON channel_messages
WHEN NEW.deleted=1
BEGIN
    UPDATE media SET sequence=NULL WHERE sequence=NEW.sequence;
END;
-- The post was deleted, or its row went with a channel, a group or old history.
CREATE TRIGGER release_media AFTER UPDATE OF sequence ON media
WHEN NEW.sequence IS NULL
BEGIN
    DELETE FROM media WHERE id=NEW.id AND size IS NULL;
    UPDATE media SET expires=0 WHERE id=NEW.id;
END;
PRAGMA user_version=21;
