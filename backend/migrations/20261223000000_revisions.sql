CREATE TABLE server_revisions (
 id INTEGER PRIMARY KEY,
 server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
 at INTEGER NOT NULL, software TEXT NOT NULL, version TEXT NOT NULL,
 port INTEGER NOT NULL, memory_mb INTEGER NOT NULL, autopause INTEGER NOT NULL
);
CREATE INDEX revisions_by_server ON server_revisions(server_id,id);
CREATE TRIGGER record_server_revision AFTER UPDATE OF server_type, version, port, memory_mb, autopause ON servers
WHEN OLD.server_type <> NEW.server_type OR OLD.version <> NEW.version OR OLD.port <> NEW.port OR OLD.memory_mb <> NEW.memory_mb OR OLD.autopause <> NEW.autopause
BEGIN
 INSERT INTO server_revisions(server_id,at,software,version,port,memory_mb,autopause)
 VALUES(OLD.id,unixepoch(),OLD.server_type,OLD.version,OLD.port,OLD.memory_mb,OLD.autopause);
 DELETE FROM server_revisions WHERE server_id=OLD.id AND id NOT IN (SELECT id FROM server_revisions WHERE server_id=OLD.id ORDER BY id DESC LIMIT 50);
END;
