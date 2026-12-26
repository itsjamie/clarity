-- Migration 19. Any emoji can be a reaction, and one person can use several.
-- A reaction belongs to the message, not to one version of it, so an edit
-- keeps it. Which emoji exist is up to the server's list, not this schema.
--
-- The container has only 16 MiB for temporary files. So the old table moves
-- aside instead of into a copy, and the new index is there before the rows.
DROP TRIGGER clear_reactions;
ALTER TABLE reactions RENAME TO old_reactions;
-- A new row gets the highest id, so the ids also tell who came first.
CREATE TABLE reactions (
    id INTEGER PRIMARY KEY,
    sequence INTEGER NOT NULL REFERENCES channel_messages(sequence) ON DELETE CASCADE,
    group_id TEXT NOT NULL,
    account TEXT NOT NULL,
    signer TEXT NOT NULL CHECK(length(signer)=13),
    emoji TEXT NOT NULL CHECK(length(CAST(emoji AS BLOB)) BETWEEN 1 AND 64),
    UNIQUE(sequence,account,emoji),
    FOREIGN KEY(group_id,account) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE INDEX reactions_by_member ON reactions(group_id,account);
INSERT INTO reactions(id,sequence,group_id,account,signer,emoji)
SELECT rowid,sequence,group_id,account,signer,CASE choice
    WHEN 'like' THEN char(0x1F44D)
    WHEN 'love' THEN char(0x2764,0xFE0F)
    WHEN 'laugh' THEN char(0x1F602)
    WHEN 'celebrate' THEN char(0x1F389)
    WHEN 'surprised' THEN char(0x1F62E)
END FROM old_reactions;
DROP TABLE old_reactions;
CREATE TRIGGER clear_reactions AFTER UPDATE OF deleted ON channel_messages
WHEN NEW.deleted=1
BEGIN
    DELETE FROM reactions WHERE sequence=NEW.sequence;
END;
PRAGMA user_version=19;
