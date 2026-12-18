-- Docker integration: full server records.
--
-- The previous `servers` table was a stub that no endpoint could fill, so
-- it (and the grants that reference it) cannot hold real data yet. It is
-- recreated instead of altered, because SQLite cannot add NOT NULL / UNIQUE
-- columns to an existing table. The child table is dropped first so no
-- ON DELETE CASCADE fires.
DROP TABLE server_permissions;
DROP TABLE servers;

-- `id` is a lowercase hyphenated UUID; the container is named
-- `craftd-<id>` and labelled `craftd.managed=true`, `craftd.server_id=<id>`.
-- Resource limits are stored per server so that quotas for multi-tenant
-- hosting can be enforced later; NULL means "no limit".
CREATE TABLE servers (
    id               TEXT    PRIMARY KEY NOT NULL CHECK (length(id) = 36),
    name             TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 32),
    -- The owner always has full access to the server (capped by their role).
    owner_user_id    INTEGER REFERENCES users (id) ON DELETE SET NULL,
    server_type      TEXT    NOT NULL
                     CHECK (server_type IN ('VANILLA', 'PAPER', 'FABRIC', 'FORGE', 'NEOFORGE')),
    version          TEXT    NOT NULL CHECK (length(version) BETWEEN 1 AND 32),
    -- Host port mapped to the container's Minecraft port (25565/tcp).
    port             INTEGER NOT NULL UNIQUE CHECK (port BETWEEN 1024 AND 65535),
    -- Java heap (MEMORY); the container limit adds JVM overhead on top.
    memory_mb        INTEGER NOT NULL CHECK (memory_mb > 0),
    cpu_limit        REAL    CHECK (cpu_limit IS NULL OR cpu_limit > 0),
    disk_limit_mb    INTEGER CHECK (disk_limit_mb IS NULL OR disk_limit_mb > 0),
    autopause        INTEGER NOT NULL DEFAULT 1 CHECK (autopause IN (0, 1)),
    -- When the creator accepted the Minecraft EULA (unix seconds).
    eula_accepted_at INTEGER NOT NULL,
    -- NULL until the container has been created.
    container_id     TEXT,
    -- Random secret; never logged or sent to the frontend.
    rcon_password    TEXT    NOT NULL,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL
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
