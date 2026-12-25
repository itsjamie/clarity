-- Migration 20. What a linked device calls itself, for its owner's list.
-- The devices from before have no name.
ALTER TABLE device_grants ADD COLUMN name TEXT CHECK(length(name) BETWEEN 1 AND 40);
-- A version of 19 that was never released kept this table.
DROP TABLE IF EXISTS channel_activity;
PRAGMA user_version=20;
