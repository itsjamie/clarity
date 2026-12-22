-- Migration 1. The caller runs migrations and user_version updates atomically.
CREATE TABLE identities (
    code TEXT PRIMARY KEY,
    public_key BLOB NOT NULL UNIQUE CHECK (length(public_key) = 32)
) STRICT;

CREATE TABLE groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 48),
    owner TEXT NOT NULL,
    FOREIGN KEY (id, owner) REFERENCES members(group_id, code)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

-- Ownership is derived from groups.owner, so it can never be duplicated.
CREATE TABLE members (
    group_id TEXT NOT NULL REFERENCES groups ON DELETE CASCADE,
    code TEXT NOT NULL REFERENCES identities(code),
    moderator INTEGER NOT NULL DEFAULT 0 CHECK (moderator IN (0, 1)),
    PRIMARY KEY (group_id, code)
) STRICT;
CREATE INDEX memberships_by_actor ON members(code);

CREATE TABLE bans (
    group_id TEXT NOT NULL REFERENCES groups ON DELETE CASCADE,
    code TEXT NOT NULL REFERENCES identities(code),
    PRIMARY KEY (group_id, code)
) STRICT;
CREATE INDEX bans_by_actor ON bans(code);

-- A ban retains the pin after membership ends. Remove unreferenced pins,
-- including on cascaded deletes, without scanning unrelated groups.
CREATE TRIGGER forget_member AFTER DELETE ON members
BEGIN
    DELETE FROM identities WHERE code = OLD.code
        AND NOT EXISTS (SELECT 1 FROM members WHERE code = OLD.code)
        AND NOT EXISTS (SELECT 1 FROM bans WHERE code = OLD.code);
END;
CREATE TRIGGER forget_ban AFTER DELETE ON bans
BEGIN
    DELETE FROM identities WHERE code = OLD.code
        AND NOT EXISTS (SELECT 1 FROM members WHERE code = OLD.code)
        AND NOT EXISTS (SELECT 1 FROM bans WHERE code = OLD.code);
END;

CREATE TABLE channels (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES groups ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 48),
    kind TEXT NOT NULL CHECK (kind IN ('text', 'voice')),
    UNIQUE (group_id, kind, name COLLATE NOCASE)
) STRICT;

CREATE TABLE invites (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL,
    issuer TEXT NOT NULL,
    digest BLOB NOT NULL UNIQUE CHECK (length(digest) = 32),
    expires_at INTEGER NOT NULL CHECK (expires_at > 0),
    FOREIGN KEY (group_id, issuer) REFERENCES members(group_id, code) ON DELETE CASCADE
) STRICT;
CREATE INDEX invites_by_group ON invites(group_id, expires_at);
PRAGMA user_version = 1;
