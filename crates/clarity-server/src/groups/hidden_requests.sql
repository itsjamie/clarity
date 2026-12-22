-- Migration 16. A sender must not learn of a block from a request that
-- disappears. The recipient's block hides it. Only the sender's cancels it.
DROP TRIGGER cancel_blocked_requests;
CREATE TRIGGER cancel_blocked_requests AFTER INSERT ON blocks BEGIN
    DELETE FROM direct_requests WHERE
        NEW.account IN (sender,signer) AND NEW.target=recipient;
END;
PRAGMA user_version=16;
