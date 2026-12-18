-- Modrinth integration: mods and plugins installed through craftd, and the
-- modpack a server was created from.

-- One row per installed project. `filename` lives in `folder` inside the
-- server directory and was validated before it was written.
CREATE TABLE server_mods (
    server_id      TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    project_id     TEXT    NOT NULL CHECK (length(project_id) BETWEEN 2 AND 64),
    slug           TEXT    NOT NULL,
    title          TEXT    NOT NULL,
    version_id     TEXT    NOT NULL,
    version_number TEXT    NOT NULL,
    folder         TEXT    NOT NULL CHECK (folder IN ('mods', 'plugins')),
    filename       TEXT    NOT NULL CHECK (length(filename) BETWEEN 5 AND 128),
    -- Lowercase hex SHA-512 of the file as listed by Modrinth.
    sha512         TEXT    NOT NULL CHECK (length(sha512) = 128),
    installed_at   INTEGER NOT NULL,
    PRIMARY KEY (server_id, project_id)
) STRICT;

-- Set for servers created with `TYPE=MODRINTH`.
CREATE TABLE server_modpacks (
    server_id  TEXT PRIMARY KEY NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    project_id TEXT NOT NULL,
    version_id TEXT NOT NULL,
    title      TEXT NOT NULL
) STRICT;
