-- Backups, per-server schedules and instance settings.

-- Instance-wide settings edited in the UI (key/value). Currently:
-- `backup_dir` (absolute path of the backup target directory).
CREATE TABLE settings (
    key   TEXT PRIMARY KEY NOT NULL CHECK (length(key) BETWEEN 1 AND 64),
    value TEXT NOT NULL CHECK (length(value) <= 4096)
) STRICT;

-- One row per backup archive. The archive lives outside the server's data
-- directory, so the file manager cannot reach it. Deleting a server removes
-- the rows; the archives are removed by the delete handler unless the data
-- is kept.
CREATE TABLE backups (
    id          TEXT    PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    server_id   TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('manual', 'scheduled')),
    status      TEXT    NOT NULL CHECK (status IN ('running', 'complete', 'failed')),
    -- Absolute path of the .tar.zst file. Never sent to clients. Stored per
    -- backup so that changing the backup directory leaves old backups usable.
    path        TEXT    NOT NULL,
    -- Size of the archive file.
    size_bytes  INTEGER NOT NULL DEFAULT 0 CHECK (size_bytes >= 0),
    -- Size of the data before compression (progress of a restore).
    raw_bytes   INTEGER NOT NULL DEFAULT 0 CHECK (raw_bytes >= 0),
    -- Stable error code (failed) or warning code (complete), see
    -- `backups::BackupError::code`.
    error       TEXT,
    -- Username at the time; NULL for scheduled backups.
    created_by  TEXT,
    created_at  INTEGER NOT NULL,
    finished_at INTEGER
) STRICT;

CREATE INDEX backups_server ON backups (server_id, created_at DESC);

-- Generic per-server schedules. Phase 4a only uses kind = 'backup'; the
-- scheduler of phase 4b adds more kinds (restart, command, ...) and may add
-- kind-specific columns. `kind` is validated in code, not by a CHECK, so new
-- kinds need no table rebuild.
CREATE TABLE schedules (
    id             INTEGER PRIMARY KEY,
    server_id      TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    kind           TEXT    NOT NULL CHECK (length(kind) BETWEEN 1 AND 32),
    enabled        INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    frequency      TEXT    NOT NULL CHECK (frequency IN ('daily', 'weekly', 'interval')),
    -- Daily/weekly: minutes after local midnight.
    minute_of_day  INTEGER NOT NULL DEFAULT 0 CHECK (minute_of_day BETWEEN 0 AND 1439),
    -- Weekly: 0 = Monday ... 6 = Sunday.
    weekday        INTEGER NOT NULL DEFAULT 0 CHECK (weekday BETWEEN 0 AND 6),
    -- Interval: run every N hours.
    interval_hours INTEGER NOT NULL DEFAULT 24 CHECK (interval_hours BETWEEN 1 AND 720),
    -- Fixed offset of the "local" time of daily/weekly schedules, in minutes
    -- east of UTC (what the browser reported when saving).
    utc_offset_min INTEGER NOT NULL DEFAULT 0 CHECK (utc_offset_min BETWEEN -840 AND 840),
    -- Backups: how many scheduled backups to keep.
    keep_last      INTEGER NOT NULL DEFAULT 7 CHECK (keep_last BETWEEN 1 AND 1000),
    -- Unix seconds; NULL while disabled.
    next_run_at    INTEGER,
    last_run_at    INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX schedules_one_backup_per_server ON schedules (server_id) WHERE kind = 'backup';
CREATE INDEX schedules_due ON schedules (next_run_at) WHERE enabled = 1;
