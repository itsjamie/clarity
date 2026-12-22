-- Migration 10. Pending consent is bound to two current memberships.
-- There is no message channel and no device authority from a request.
CREATE TABLE direct_requests (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    sender TEXT NOT NULL,
    recipient TEXT NOT NULL CHECK(recipient<>sender),
    signer TEXT NOT NULL,
    signing_key BLOB NOT NULL CHECK(length(signing_key)=32),
    FOREIGN KEY(source,sender) REFERENCES members(group_id,code) ON DELETE CASCADE,
    FOREIGN KEY(source,recipient) REFERENCES members(group_id,code) ON DELETE CASCADE
) STRICT;
CREATE UNIQUE INDEX pending_pair ON direct_requests(min(sender,recipient),max(sender,recipient));
CREATE INDEX requests_sent ON direct_requests(sender);
CREATE INDEX requests_received ON direct_requests(recipient);
CREATE INDEX requests_source ON direct_requests(source);
CREATE TRIGGER cancel_device_requests AFTER DELETE ON device_grants BEGIN
    DELETE FROM direct_requests WHERE sender=OLD.account AND signing_key=OLD.device_key;
END;
CREATE TRIGGER cancel_banned_requests AFTER INSERT ON bans BEGIN
    DELETE FROM direct_requests WHERE source=NEW.group_id AND signer=NEW.code;
END;
CREATE TRIGGER cancel_blocked_requests AFTER INSERT ON blocks BEGIN
    DELETE FROM direct_requests WHERE
        (NEW.account=recipient AND NEW.target IN (sender,signer)) OR
        (NEW.account IN (sender,signer) AND NEW.target=recipient);
END;

-- Accepted pairs own a dedicated immutable two-member channel. Source
-- group membership no longer has any bearing on access.
CREATE TABLE direct_pairs (
    id TEXT PRIMARY KEY REFERENCES groups(id) ON DELETE CASCADE,
    first_code TEXT NOT NULL,
    second_code TEXT NOT NULL CHECK(first_code<second_code),
    UNIQUE(first_code,second_code),
    FOREIGN KEY(id,first_code) REFERENCES members(group_id,code),
    FOREIGN KEY(id,second_code) REFERENCES members(group_id,code)
) STRICT;
CREATE INDEX pairs_second ON direct_pairs(second_code);
CREATE TRIGGER prevent_direct_join BEFORE INSERT ON members
WHEN EXISTS(SELECT 1 FROM direct_pairs WHERE id=NEW.group_id)
BEGIN SELECT RAISE(ABORT,'closed membership'); END;
PRAGMA user_version=10;
