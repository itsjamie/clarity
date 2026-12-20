-- Migration 5. Only the consent is durable. Live keys remain in memory.
CREATE TABLE roster_consent (
    group_id TEXT NOT NULL,
    account TEXT NOT NULL,
    signer BLOB NOT NULL CHECK(length(signer)=32),
    signer_code TEXT NOT NULL,
    PRIMARY KEY(group_id,account,signer),
    FOREIGN KEY(group_id,account) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE INDEX roster_by_device ON roster_consent(account,signer);

CREATE TRIGGER forget_device_presence AFTER DELETE ON device_grants
BEGIN
    DELETE FROM roster_consent WHERE account=OLD.account AND signer=OLD.device_key;
END;
CREATE TRIGGER forget_original_presence AFTER INSERT ON primary_replacements
BEGIN
    DELETE FROM roster_consent WHERE account=NEW.account;
END;
CREATE TRIGGER forget_replacement_presence AFTER UPDATE ON primary_replacements
BEGIN
    DELETE FROM roster_consent WHERE account=NEW.account;
END;
CREATE TRIGGER forget_banned_presence AFTER INSERT ON bans
BEGIN
    DELETE FROM roster_consent WHERE group_id=NEW.group_id AND signer_code=NEW.code;
END;
PRAGMA user_version = 5;
