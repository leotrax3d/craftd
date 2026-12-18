-- Per-server statistics: one table for all resolutions, plus player sessions.

-- `res` 0 holds raw samples (every 30 s, kept 48 hours), 1 holds 5-minute
-- averages (kept 30 days) and 2 hourly ones (kept a year). Raw rows have
-- the same columns, with average and maximum being the same value. `ts` is
-- the start of the bucket in unix seconds. The primary key doubles as the
-- (server_id, ts) index every query uses.
CREATE TABLE server_stats (
    server_id    TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    res          INTEGER NOT NULL CHECK (res IN (0, 1, 2)),
    ts           INTEGER NOT NULL,
    players_avg  REAL,
    players_max  REAL,
    tps_avg      REAL,
    tps_min      REAL,
    mspt_avg     REAL,
    mspt_max     REAL,
    cpu_avg      REAL,
    cpu_max      REAL,
    mem_avg      REAL,
    mem_max      REAL,
    mem_limit_mb REAL,
    rx_bps       REAL,
    tx_bps       REAL,
    disk_mb      REAL,
    -- Samples per state, for uptime: running, sleeping (autopause),
    -- stopped and crashed.
    n_run        INTEGER NOT NULL DEFAULT 0,
    n_sleep      INTEGER NOT NULL DEFAULT 0,
    n_stop       INTEGER NOT NULL DEFAULT 0,
    n_crash      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (server_id, res, ts)
) STRICT, WITHOUT ROWID;

-- One row per visit of a player. `left_at` is NULL while they are online.
-- Derived from the sampled lists of online players, so a visit is only as
-- exact as the sampling interval.
CREATE TABLE player_sessions (
    id        INTEGER PRIMARY KEY,
    server_id TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    name      TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 16),
    joined_at INTEGER NOT NULL,
    left_at   INTEGER
) STRICT;

CREATE INDEX player_sessions_server ON player_sessions (server_id, joined_at);
CREATE INDEX player_sessions_open ON player_sessions (server_id) WHERE left_at IS NULL;
