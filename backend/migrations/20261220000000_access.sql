CREATE TABLE session_index (
    handle INTEGER PRIMARY KEY AUTOINCREMENT,
    session_key TEXT UNIQUE NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    seen INTEGER NOT NULL,
    expires INTEGER NOT NULL
) STRICT;
CREATE INDEX session_owner ON session_index(user_id);
CREATE TABLE passkeys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credential TEXT UNIQUE NOT NULL,
    payload TEXT NOT NULL,
    created INTEGER NOT NULL
) STRICT;
CREATE TABLE ceremonies (
    nonce TEXT PRIMARY KEY NOT NULL,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    payload TEXT NOT NULL,
    expires INTEGER NOT NULL
) STRICT;
CREATE TRIGGER invalidate_access AFTER UPDATE OF password_hash ON users
BEGIN
    DELETE FROM sessions WHERE id IN (SELECT session_key FROM session_index WHERE user_id = NEW.id);
    DELETE FROM ceremonies WHERE user_id = NEW.id;
    DELETE FROM passkeys WHERE user_id = NEW.id;
END;
CREATE TABLE mod_snapshots (
    server_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(server_id,project_id),
    FOREIGN KEY(server_id,project_id) REFERENCES server_mods(server_id,project_id) ON DELETE CASCADE
) STRICT;
