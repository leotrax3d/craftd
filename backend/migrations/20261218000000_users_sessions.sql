-- Users and login sessions.
-- AUTOINCREMENT prevents id reuse after a user is deleted, so future
-- references (server owners, audit log entries) never point at a new user.
CREATE TABLE users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT    NOT NULL,
    role          TEXT    NOT NULL CHECK (role IN ('admin', 'moderator', 'viewer')),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;

-- Session store used by tower-sessions (schema of tower-sessions-sqlx-store).
-- `id` is the SHA-256 hash of the session cookie value, never the value
-- itself (see auth::store). `data` holds the logged-in user id.
CREATE TABLE sessions (
    id          TEXT PRIMARY KEY NOT NULL,
    data        BLOB NOT NULL,
    expiry_date INTEGER NOT NULL
);

CREATE INDEX sessions_expiry_date ON sessions (expiry_date);
