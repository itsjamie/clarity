-- Existing online-only consent never grants voice channel visibility.
ALTER TABLE roster_consent ADD COLUMN include_voice INTEGER NOT NULL DEFAULT 0
    CHECK(include_voice IN (0,1));
PRAGMA user_version = 6;
