-- Optional TOTP two-factor authentication.
-- `secret_enc` is the TOTP secret encrypted with XChaCha20-Poly1305 under a
-- key kept in `CRAFTD_DATA_DIR/totp.key` (see auth::totp); it is never stored
-- in plain text. A row with `enabled_at IS NULL` is an enrollment that has
-- not been confirmed with a valid code yet and does not affect login.
-- `last_step` is the TOTP time step of the last accepted code: codes from
-- that step or earlier are rejected, so a code cannot be replayed.
CREATE TABLE user_totp (
    user_id    INTEGER PRIMARY KEY NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    secret_enc BLOB    NOT NULL,
    enabled_at INTEGER,
    last_step  INTEGER,
    created_at INTEGER NOT NULL
) STRICT;

-- Single-use backup codes. Only the SHA-256 hash of each code is stored;
-- the codes are 80-bit random values, so a fast hash is sufficient.
CREATE TABLE user_backup_codes (
    id        INTEGER PRIMARY KEY,
    user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash BLOB    NOT NULL,
    used_at   INTEGER,
    UNIQUE (user_id, code_hash)
) STRICT;
