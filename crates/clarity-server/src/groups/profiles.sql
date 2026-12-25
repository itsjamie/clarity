-- Migration 18. One name per account, shown to everyone who can see it.
CREATE TABLE profiles (
    account TEXT PRIMARY KEY REFERENCES identities(code) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 40)
) STRICT;

-- A ban, block or old message can keep the identity pin after the last
-- membership ends. The name must not stay with it.
CREATE TRIGGER forget_profile AFTER DELETE ON members
WHEN NOT EXISTS (SELECT 1 FROM members WHERE code=OLD.code)
BEGIN
    DELETE FROM profiles WHERE account=OLD.code;
END;

-- These lists outlive a shared membership. Each keeps the name as it was
-- when the entry was made, so a later name never reaches a former contact.
ALTER TABLE bans ADD COLUMN name TEXT CHECK(length(name) BETWEEN 1 AND 40);
ALTER TABLE blocks ADD COLUMN name TEXT CHECK(length(name) BETWEEN 1 AND 40);
ALTER TABLE direct_archives ADD COLUMN name TEXT CHECK(length(name) BETWEEN 1 AND 40);
PRAGMA user_version=18;
