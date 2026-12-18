-- Scheduler: restart and command schedules, time zones, run history, and
-- per-server crash handling.

-- `schedules` is rebuilt, because the frequency CHECK gains 'cron' and the
-- fixed `utc_offset_min` is replaced by an IANA time zone (SQLite cannot
-- alter a CHECK). Nothing references the table yet.
CREATE TABLE schedules_new (
    id             INTEGER PRIMARY KEY,
    server_id      TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    -- 'backup', 'restart' or 'command'; validated in code, so a new kind
    -- needs no table rebuild.
    kind           TEXT    NOT NULL CHECK (length(kind) BETWEEN 1 AND 32),
    enabled        INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    frequency      TEXT    NOT NULL CHECK (frequency IN ('daily', 'weekly', 'interval', 'cron')),
    -- Daily/weekly: minutes after local midnight (in `timezone`).
    minute_of_day  INTEGER NOT NULL DEFAULT 0 CHECK (minute_of_day BETWEEN 0 AND 1439),
    -- Weekly: 0 = Monday ... 6 = Sunday (in `timezone`).
    weekday        INTEGER NOT NULL DEFAULT 0 CHECK (weekday BETWEEN 0 AND 6),
    -- Interval: run every N hours.
    interval_hours INTEGER NOT NULL DEFAULT 24 CHECK (interval_hours BETWEEN 1 AND 720),
    -- Cron: five-field expression (minute hour day month weekday), evaluated
    -- in `timezone`.
    cron_expr      TEXT    CHECK (cron_expr IS NULL OR length(cron_expr) BETWEEN 1 AND 100),
    -- IANA time zone name, so daylight saving time is followed.
    timezone       TEXT    NOT NULL DEFAULT 'UTC' CHECK (length(timezone) BETWEEN 1 AND 64),
    -- Backups: how many scheduled backups to keep.
    keep_last      INTEGER NOT NULL DEFAULT 7 CHECK (keep_last BETWEEN 1 AND 1000),
    -- Commands: the RCON command to run.
    command        TEXT    CHECK (command IS NULL OR length(command) BETWEEN 1 AND 1000),
    -- Restarts: announce the restart in chat 10 min, 1 min and 10 s ahead.
    announce       INTEGER NOT NULL DEFAULT 1 CHECK (announce IN (0, 1)),
    -- Texts of the three announcements; NULL uses the built-in English text.
    msg_10m        TEXT    CHECK (msg_10m IS NULL OR length(msg_10m) BETWEEN 1 AND 200),
    msg_1m         TEXT    CHECK (msg_1m IS NULL OR length(msg_1m) BETWEEN 1 AND 200),
    msg_10s        TEXT    CHECK (msg_10s IS NULL OR length(msg_10s) BETWEEN 1 AND 200),
    -- Unix seconds; NULL while disabled.
    next_run_at    INTEGER,
    last_run_at    INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
) STRICT;

-- Existing schedules (all backups) keep their local time. The browser's
-- fixed offset becomes the matching `Etc/GMT` zone (note the inverted sign
-- of those names). Offsets without such a zone (half hours, beyond UTC-12)
-- become the same moment in UTC, moving the weekday if midnight is crossed.
INSERT INTO schedules_new (id, server_id, kind, enabled, frequency, minute_of_day, weekday,
                           interval_hours, timezone, keep_last, next_run_at, last_run_at,
                           created_at, updated_at)
SELECT id, server_id, kind, enabled, frequency,
       CASE WHEN utc_offset_min % 60 = 0 AND utc_offset_min BETWEEN -720 AND 840
            THEN minute_of_day
            ELSE (minute_of_day - utc_offset_min + 1440) % 1440 END,
       CASE WHEN utc_offset_min % 60 = 0 AND utc_offset_min BETWEEN -720 AND 840
            THEN weekday
            WHEN minute_of_day - utc_offset_min < 0 THEN (weekday + 6) % 7
            WHEN minute_of_day - utc_offset_min >= 1440 THEN (weekday + 1) % 7
            ELSE weekday END,
       interval_hours,
       CASE WHEN utc_offset_min = 0 THEN 'UTC'
            WHEN utc_offset_min % 60 = 0 AND utc_offset_min BETWEEN -720 AND 840
            THEN 'Etc/GMT' || CASE WHEN utc_offset_min > 0 THEN '-' ELSE '+' END
                 || (abs(utc_offset_min) / 60)
            ELSE 'UTC' END,
       keep_last, next_run_at, last_run_at, created_at, updated_at
FROM schedules;

DROP TABLE schedules;
ALTER TABLE schedules_new RENAME TO schedules;

CREATE UNIQUE INDEX schedules_one_backup_per_server ON schedules (server_id) WHERE kind = 'backup';
CREATE INDEX schedules_server ON schedules (server_id);
CREATE INDEX schedules_due ON schedules (next_run_at) WHERE enabled = 1;

-- The most recent executions of each schedule (pruned to the last few per
-- schedule when a run is recorded).
CREATE TABLE schedule_runs (
    id          INTEGER PRIMARY KEY,
    schedule_id INTEGER NOT NULL REFERENCES schedules (id) ON DELETE CASCADE,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER NOT NULL,
    -- 'skipped': the run did not apply (server asleep or stopped).
    -- 'missed': craftd was not running at the time; nothing is run late.
    status      TEXT    NOT NULL CHECK (status IN ('success', 'failed', 'skipped', 'missed')),
    -- Stable code, translated by the UI.
    message     TEXT    CHECK (message IS NULL OR length(message) <= 200)
) STRICT;

CREATE INDEX schedule_runs_schedule ON schedule_runs (schedule_id, id DESC);

-- Crash handling. `crashed_at` is set when the server crashed and craftd gave
-- up restarting it; the server shows as "crashed" until it is started again.
ALTER TABLE servers ADD COLUMN crash_restart INTEGER NOT NULL DEFAULT 1 CHECK (crash_restart IN (0, 1));
ALTER TABLE servers ADD COLUMN crash_max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (crash_max_attempts BETWEEN 1 AND 20);
ALTER TABLE servers ADD COLUMN crash_window_min INTEGER NOT NULL DEFAULT 10 CHECK (crash_window_min BETWEEN 1 AND 1440);
ALTER TABLE servers ADD COLUMN crashed_at INTEGER;
