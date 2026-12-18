CREATE TABLE server_backup_exclusions (
    server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    PRIMARY KEY (server_id, path)
) STRICT;
