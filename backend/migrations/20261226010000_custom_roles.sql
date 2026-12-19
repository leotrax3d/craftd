CREATE TABLE custom_roles (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK (length(name) BETWEEN 1 AND 48),
    permissions INTEGER NOT NULL CHECK (permissions BETWEEN 1 AND 127)
) STRICT;

ALTER TABLE users ADD COLUMN custom_role_id INTEGER REFERENCES custom_roles (id) ON DELETE SET NULL
    CHECK (custom_role_id IS NULL OR role = 'viewer');
CREATE INDEX users_custom_role ON users (custom_role_id) WHERE custom_role_id IS NOT NULL;
