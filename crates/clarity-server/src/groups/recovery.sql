-- Migration 3. A replacement controls the original identity without
-- changing its public identifier, memberships or bans.
CREATE TABLE primary_replacements (
    account TEXT PRIMARY KEY REFERENCES identities(code) ON DELETE CASCADE,
    signer BLOB NOT NULL CHECK (length(signer) = 32)
) STRICT;

CREATE TABLE recovery_tokens (
    account TEXT PRIMARY KEY REFERENCES identities(code) ON DELETE CASCADE,
    digest BLOB NOT NULL UNIQUE CHECK (length(digest) = 32)
) STRICT;

CREATE TRIGGER forget_recovery AFTER DELETE ON members
WHEN NOT EXISTS (SELECT 1 FROM members WHERE code = OLD.code)
BEGIN
    DELETE FROM recovery_tokens WHERE account = OLD.code;
END;
PRAGMA user_version = 3;
