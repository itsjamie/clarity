-- Migration 4. Losing group membership must never undo a safety choice.
CREATE TABLE blocks (
    account TEXT NOT NULL REFERENCES identities(code),
    target TEXT NOT NULL CHECK (length(target)=13 AND account<>target),
    PRIMARY KEY(account,target)
) STRICT;

DROP TRIGGER forget_member;
DROP TRIGGER forget_ban;
CREATE VIEW unused_identities AS
    SELECT code FROM identities i
    WHERE NOT EXISTS (SELECT 1 FROM members WHERE code=i.code)
      AND NOT EXISTS (SELECT 1 FROM bans WHERE code=i.code)
      AND NOT EXISTS (SELECT 1 FROM blocks WHERE account=i.code);
CREATE TRIGGER forget_member AFTER DELETE ON members
BEGIN
    DELETE FROM identities WHERE code=OLD.code AND code IN
        (SELECT code FROM unused_identities WHERE code=OLD.code);
END;
CREATE TRIGGER forget_ban AFTER DELETE ON bans
BEGIN
    DELETE FROM identities WHERE code=OLD.code AND code IN
        (SELECT code FROM unused_identities WHERE code=OLD.code);
END;
CREATE TRIGGER forget_blocker AFTER DELETE ON blocks
BEGIN
    DELETE FROM identities WHERE code=OLD.account AND code IN
        (SELECT code FROM unused_identities WHERE code=OLD.account);
END;
PRAGMA user_version = 4;
