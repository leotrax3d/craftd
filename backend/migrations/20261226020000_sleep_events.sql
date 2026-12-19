CREATE TABLE server_sleep_events (
    server_id TEXT NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    ts INTEGER NOT NULL,
    sleeping INTEGER NOT NULL CHECK (sleeping IN (0, 1)),
    PRIMARY KEY (server_id, ts)
) STRICT;

CREATE INDEX server_sleep_events_time ON server_sleep_events (ts);

-- Existing adjacent raw samples still carry the transition time.
INSERT INTO server_sleep_events (server_id, ts, sleeping)
SELECT cur.server_id, cur.ts, cur.n_sleep
FROM server_stats cur JOIN server_stats prev
    ON prev.server_id = cur.server_id AND prev.res = 0 AND prev.ts = cur.ts - 30
WHERE cur.res = 0
    AND ((prev.n_run = 1 AND cur.n_sleep = 1) OR (prev.n_sleep = 1 AND cur.n_run = 1));

CREATE TRIGGER record_autopause_transition AFTER INSERT ON server_stats WHEN NEW.res = 0 BEGIN
    DELETE FROM server_sleep_events WHERE server_id = NEW.server_id AND ts = NEW.ts;
    INSERT INTO server_sleep_events (server_id, ts, sleeping)
    SELECT NEW.server_id, NEW.ts, NEW.n_sleep FROM server_stats prev
    WHERE prev.server_id = NEW.server_id AND prev.res = 0 AND prev.ts = NEW.ts - 30
        AND ((prev.n_run = 1 AND NEW.n_sleep = 1) OR (prev.n_sleep = 1 AND NEW.n_run = 1));
END;
