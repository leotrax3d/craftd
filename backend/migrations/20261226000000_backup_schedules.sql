ALTER TABLE schedules ADD COLUMN restart_after_backup INTEGER NOT NULL DEFAULT 0
    CHECK (restart_after_backup IN (0, 1) AND (kind = 'backup' OR restart_after_backup = 0));

ALTER TABLE backups ADD COLUMN schedule_id INTEGER REFERENCES schedules (id) ON DELETE SET NULL;

-- Only the existing single backup schedule can own legacy scheduled archives.
UPDATE backups
SET schedule_id = (SELECT id FROM schedules WHERE server_id = backups.server_id AND kind = 'backup')
WHERE kind = 'scheduled';

DROP INDEX schedules_one_backup_per_server;
CREATE INDEX backups_schedule ON backups (schedule_id, created_at DESC) WHERE schedule_id IS NOT NULL;

-- A completed job can still be writing history after its schedule was
-- deleted. Never let a newly created schedule reuse that identifier.
CREATE TABLE schedule_id_sequence (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    last_id INTEGER NOT NULL
) STRICT;
INSERT INTO schedule_id_sequence (singleton, last_id) SELECT 1, COALESCE(MAX(id), 0) FROM schedules;
