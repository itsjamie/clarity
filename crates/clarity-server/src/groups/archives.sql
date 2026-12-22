-- Migration 12. Retired channels have exactly one remaining membership.
-- Keep the channel and message IDs stable, outside ordinary group roles.
CREATE TABLE direct_archives (
    id TEXT PRIMARY KEY REFERENCES groups(id) ON DELETE CASCADE,
    keeper TEXT NOT NULL,
    peer TEXT NOT NULL CHECK(length(peer)=13 AND peer<>keeper),
    ended_at INTEGER NOT NULL CHECK(ended_at>=0),
    FOREIGN KEY(id,keeper) REFERENCES members(group_id,code)
) STRICT;
CREATE INDEX archives_by_keeper ON direct_archives(keeper);
CREATE VIEW direct_spaces AS
    SELECT id FROM direct_pairs UNION ALL SELECT id FROM direct_archives;
DROP TRIGGER prevent_direct_join;
CREATE TRIGGER prevent_direct_join BEFORE INSERT ON members
WHEN EXISTS(SELECT 1 FROM direct_spaces WHERE id=NEW.group_id)
BEGIN SELECT RAISE(ABORT,'closed membership'); END;
PRAGMA user_version=12;
