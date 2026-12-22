-- Reactions belong to a membership and one version of a retained message.
CREATE TABLE reactions (
    sequence INTEGER NOT NULL REFERENCES channel_messages(sequence) ON DELETE CASCADE,
    group_id TEXT NOT NULL,
    account TEXT NOT NULL,
    signer TEXT NOT NULL CHECK(length(signer)=13),
    choice TEXT NOT NULL CHECK(choice IN ('like','love','laugh','celebrate','surprised')),
    PRIMARY KEY(sequence,account),
    FOREIGN KEY(group_id,account) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE INDEX reactions_by_membership ON reactions(group_id,account);
CREATE TRIGGER clear_reactions AFTER UPDATE OF revision ON channel_messages
WHEN NEW.revision <> OLD.revision
BEGIN
    DELETE FROM reactions WHERE sequence=OLD.sequence;
END;
PRAGMA user_version=14;
