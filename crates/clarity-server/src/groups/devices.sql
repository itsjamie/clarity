-- Migration 2. Grants are direct and scoped to an existing account. A
-- device is free to use its own, independent memberships on other requests.
CREATE TABLE device_grants (
    account TEXT NOT NULL REFERENCES identities(code) ON DELETE CASCADE,
    device_key BLOB NOT NULL CHECK (length(device_key) = 32),
    PRIMARY KEY (account, device_key)
) STRICT;

-- Ordinary and pre-migration invitations have no issuing device.
ALTER TABLE invites ADD COLUMN device_key BLOB CHECK (length(device_key) = 32);
CREATE INDEX invites_by_device ON invites(issuer, device_key) WHERE device_key IS NOT NULL;
CREATE TRIGGER forget_device_invites AFTER DELETE ON device_grants
BEGIN
    DELETE FROM invites WHERE issuer = OLD.account AND device_key = OLD.device_key;
END;

-- A ban may keep an identity pin alive after the last membership ends.
-- In that case do not resurrect old devices on a later rejoin.
CREATE TRIGGER forget_devices AFTER DELETE ON members
WHEN NOT EXISTS (SELECT 1 FROM members WHERE code = OLD.code)
BEGIN
    DELETE FROM device_grants WHERE account = OLD.code;
END;
PRAGMA user_version = 2;
