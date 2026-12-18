-- Servers (minimal stub so permissions can reference them; the Docker
-- integration extends this table). `id` is a lowercase hyphenated UUID.
-- Resource limits are stored per server so that quotas for multi-tenant
-- hosting can be enforced later; NULL means "no limit".
CREATE TABLE servers (
    id            TEXT    PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    name          TEXT    NOT NULL,
    -- The owner always has full access to the server (capped by their role).
    owner_user_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    memory_mb     INTEGER NOT NULL DEFAULT 2048 CHECK (memory_mb > 0),
    cpu_limit     REAL    CHECK (cpu_limit IS NULL OR cpu_limit > 0),
    disk_limit_mb INTEGER CHECK (disk_limit_mb IS NULL OR disk_limit_mb > 0),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

CREATE INDEX servers_owner ON servers (owner_user_id);

-- Per-server permissions for non-admin users. `permissions` is a bit set,
-- see `auth::permissions::Permission` for the meaning of each bit.
CREATE TABLE server_permissions (
    user_id     INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    server_id   TEXT    NOT NULL REFERENCES servers (id) ON DELETE CASCADE,
    permissions INTEGER NOT NULL DEFAULT 0 CHECK (permissions >= 0),
    PRIMARY KEY (user_id, server_id)
) STRICT;

CREATE INDEX server_permissions_server ON server_permissions (server_id);

-- Append-only audit log. User ids are never reused (AUTOINCREMENT), so they
-- need no foreign key; the username is copied so entries stay readable after
-- a user is deleted. Never store secrets here.
CREATE TABLE audit_log (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at     INTEGER NOT NULL,
    actor_user_id  INTEGER,
    actor_username TEXT,
    action         TEXT    NOT NULL,
    target_type    TEXT,
    target_id      TEXT,
    target_name    TEXT,
    details        TEXT,
    ip             TEXT
) STRICT;

CREATE INDEX audit_log_created_at ON audit_log (created_at);
