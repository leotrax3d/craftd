# craftd

Lightweight, self-hosted web panel for Minecraft servers (AGPL-3.0).

## First run

```bash
docker compose up -d
```

Open the panel in your browser. On first start craftd shows a setup wizard to
create the first administrator account; afterwards the wizard is disabled.

## Configuration

| Variable | Default | Purpose |
|---|---|---|
| `CRAFTD_BIND` | `0.0.0.0:8080` | listen address |
| `CRAFTD_DATA_DIR` | `/data` | SQLite DB (`craftd.db`), 2FA key (`totp.key`), server data, backups |
| `CRAFTD_PUBLIC_URL` | – | the URL you open craftd at, e.g. `https://craftd.example.com` |
| `CRAFTD_HOST_DATA_DIR` | – | absolute path of `CRAFTD_DATA_DIR` on the Docker host; required when craftd itself runs in a container (see below) |
| `CRAFTD_DOCKER_NETWORK` | – | Docker network server containers join; set it to the network craftd runs in so craftd can read player counts (the provided compose file does) |
| `CRAFTD_BACKUP_DIR` | `CRAFTD_DATA_DIR/backups` | absolute path where backups (`.tar.zst`) are stored; admins can override it in the UI; see [docs/backups.md](docs/backups.md) |
| `CRAFTD_MAX_UPLOAD_MB` | `100` | largest file-manager upload in MB (1–10240); see [docs/files.md](docs/files.md) |
| `CRAFTD_TRUSTED_PROXY` | – | comma-separated IPs/CIDRs (IPv4 and IPv6) of your reverse proxy, e.g. `172.18.0.0/16, fd00::/8`; only then is `X-Forwarded-For` used for the client IP (see below) |
| `CRAFTD_LOG` | `info` | log level |
| `DOCKER_HOST` | local socket | Docker connection |

### Server containers and `CRAFTD_HOST_DATA_DIR`

Every Minecraft server runs in its own `itzg/minecraft-server` container
(pulled automatically on first use), named `craftd-<id>` and labelled
`craftd.managed=true` / `craftd.server_id=<id>`. craftd only ever touches
containers carrying both labels with the matching id.

Server files live in `CRAFTD_DATA_DIR/servers/<id>` and are bind-mounted to
`/data` in the server container. Bind mounts are resolved by the Docker
daemon on the host, so when craftd runs in a container its own path
(`/data/...`) is not the host path. Set `CRAFTD_HOST_DATA_DIR` to the host
directory mounted at `CRAFTD_DATA_DIR`; the provided `docker-compose.yml`
mounts `/srv/craftd` and sets it accordingly. When craftd runs directly on
the host, leave it unset.

Container defaults:

- The Minecraft EULA must be accepted when creating a server; only then is
  `EULA=TRUE` set.
- Autopause is on by default: the server is suspended while nobody is online
  and wakes up on the next connection (`ENABLE_AUTOPAUSE=TRUE`,
  `MAX_TICK_LAG=-1`, `NET_RAW` capability for the wake-up listener).
- Memory: the chosen amount is the Java heap (`MEMORY`); the container limit
  adds 25 % (at least 512 MiB) for JVM overhead, without swap.
- A random RCON password is generated per server. It is stored only in the
  database and the container environment and is never logged or sent to the
  browser.
- Port: the chosen host port (1024–65535, unique per craftd instance) is
  mapped to 25565/tcp.
- Logs are capped at 3 × 10 MB and stopping waits up to 60 s for the world to be
  saved. The Docker restart policy is `no`: craftd itself restarts crashed
  servers (see [docs/scheduling.md](docs/scheduling.md)), so servers do not
  start automatically when the host reboots.
- Deleting a server requires an explicit confirmation and can keep the
  server's files on disk.
- Creating a server returns immediately with status `creating`; the image
  pull and container setup run in the background (a failure shows as
  `failed`, and the server can be deleted).

### Live console

`/servers/<id>/console` shows the container log (last 300 lines, then live)
and a command input. It uses the WebSocket
`GET /api/v1/ws/servers/<id>/console`.

- Reading needs the `view` permission, sending commands needs `console`
  (viewers are always read-only). Both are re-checked while connected, so
  revoking access also ends open consoles.
- The WebSocket upgrade needs the session cookie and an `Origin` header that
  matches the panel (`CRAFTD_PUBLIC_URL`, or else the `Host` header); other
  origins are refused with 403, as with every other state-changing request.
- Commands run over RCON (Source RCON protocol, own small client in
  `backend/src/rcon`) on port 25575 of the container, which craftd reaches by
  its Docker network address. They must be 1-1000 bytes without control
  characters, are limited to a burst of 5 plus 2 per second per connection,
  run one at a time and are written to the audit log (command text only,
  never the RCON password).
- **Sleeping servers (autopause):** opening the console never wakes a server,
  because the log comes from Docker and not from Minecraft. Sending a command
  does: craftd connects to the Minecraft port like a player would, waits up
  to 60 s for the server to resume and then runs the command. The server
  sleeps again after the usual autopause timeout.
- When the container stops the console says so and reconnects by itself once
  the server runs again; other connection losses reconnect with exponential
  backoff.

### Server status, players and resource use

The server list shows, per server, status, players, CPU and RAM. The UI makes
one request (`GET /api/v1/servers/status`) every 5 s while the browser tab is
visible. How the values are determined (cheap, and never waking a sleeping
server):

- **Status:** from `docker inspect` (running, starting while the image health
  check is pending, stopped, ...). **Sleeping** means the container runs but
  itzg's autopause has suspended the server: craftd looks for the
  `.paused` file the image keeps in `/data` while paused (one `stat` through
  the bind mount, no Docker exec). The file only counts while the container
  is running.
- **Players:** Minecraft server list ping, only for servers that are running
  and awake (a connection would wake a sleeping server). craftd connects to
  the container's address on its Docker network and falls back to the
  published port on `127.0.0.1`. When craftd runs in a container it needs to
  share a network with the servers: set `CRAFTD_DOCKER_NETWORK` to that network
  (the compose file uses a network named `craftd`). Otherwise players show as
  `–`.
- **CPU and RAM:** one non-streaming Docker stats request per running server.
  CPU is the difference between two polls (percent of one core), so it appears
  from the second poll on. RAM excludes reclaimable page cache.
- **Minecraft versions** for the create dialog come from Mojang's version
  manifest (`GET /api/v1/minecraft/versions`, releases only unless
  `?snapshots=true`), cached in memory for one hour; if Mojang cannot be
  reached the last list is served. This is the only outgoing connection craftd
  makes by itself.

### Login, cookies and `CRAFTD_PUBLIC_URL`

- Session cookies are `HttpOnly`, `SameSite=Strict` and `Secure`. Browsers do
  not store `Secure` cookies over plain HTTP, so **to log in over plain HTTP**
  (e.g. `http://192.168.1.10:8080`) set `CRAFTD_PUBLIC_URL` to exactly that URL.
  Any `https://` URL (or no value) keeps cookies `Secure`.
- State-changing API requests must carry an `Origin` header matching
  `CRAFTD_PUBLIC_URL` (or, if unset, the `Host` header) as CSRF protection.
  Behind a reverse proxy, set `CRAFTD_PUBLIC_URL`.
- Sessions expire 7 days after login. After 5 failed logins an account is
  locked for 15 minutes; each client IP may try 10 logins, then one every 30 s.
  By default craftd uses the TCP peer address, so behind a reverse proxy all
  clients share the proxy's IP for this limit and in the audit log.
- To use the real client IP, set `CRAFTD_TRUSTED_PROXY` to your proxy's
  address(es). Requests from other peers ignore `X-Forwarded-For` (so it cannot
  be spoofed). For trusted peers the header is read right to left, skipping
  trusted proxies; the first other entry is the client. A malformed header
  falls back to the peer address. An invalid value stops craftd at startup.
  Make sure the proxy sets or appends `X-Forwarded-For` and that craftd's port
  is not reachable except through it.

### Two-factor authentication (TOTP)

- Every user can enable 2FA under **Account security** (user menu): enter the
  current password, scan the QR code (rendered by craftd itself, no external
  service) or type the key into an authenticator app, and confirm with a code.
  Ten single-use backup codes are shown once; they can be regenerated later.
  Disabling 2FA or regenerating backup codes requires the password and a
  current code (or a backup code).
- With 2FA enabled, sign-in has two steps. The code must be entered within
  5 minutes of the password. Wrong codes count toward the same IP limit and
  account lockout as wrong passwords, and a code cannot be used twice.
- TOTP secrets are stored encrypted (XChaCha20-Poly1305) with a key that
  craftd generates on first start in `CRAFTD_DATA_DIR/totp.key` (mode 0600).
  **Back up this file together with `craftd.db`**: without it, nobody with 2FA
  can sign in until an administrator resets their 2FA.
- Administrators can reset another user's 2FA on the Users page (e.g. after a
  lost phone); this is recorded in the audit log.

### Users, roles and audit log

- **Administrator:** full access to everything, including user management
  (Users page) and the audit log. The last administrator cannot be deleted or
  demoted, and nobody can delete their own account or change their own role.
- Only administrators create servers; the creator becomes the owner. Owners
  have every permission on their server (capped by their role) and, like
  administrators, may delete it.
- **Moderator:** only sees servers they own or were given access to; per
  server it can be granted any of: view, console, control, files, players,
  backups, settings. Administrators grant them from the server card menu
  (**Manage access**) or via `PUT/DELETE /api/v1/servers/{id}/permissions/{user_id}`;
  every change is audit-logged. The UI hides actions a user may not perform
  (each server in the API lists the user's effective `permissions`).
- **Viewer:** like a moderator, but always read-only (view only).
- Resetting a user's password signs out all of that user's sessions; deleting
  a user signs them out immediately.
- The audit log records sign-ins (including failed ones), sign-outs, 2FA
  changes, backup code use, user management and server actions (create,
  start, stop, restart, kill, delete, console commands, permission changes, schedule changes and runs, crashes) with user, time and client IP (never
  passwords). Entries
  are kept for 365 days.

## Development

See `CLAUDE.md` for commands. Two generated artifacts are committed:

- `backend/.sqlx/`: sqlx query metadata, so the backend builds without a
  database. After changing a query or migration, regenerate it from `backend/`
  (or use `cargo sqlx prepare -- --all-targets` from `sqlx-cli`):
  ```bash
  rm -f /tmp/dev.db && cat migrations/*.sql | sqlite3 /tmp/dev.db
  rm -rf .sqlx/* && DATABASE_URL=sqlite:/tmp/dev.db SQLX_OFFLINE_DIR=$PWD/.sqlx cargo check --all-targets
  ```
- `frontend/src/api/types/`: TypeScript API types generated by `ts-rs` when
  running `cargo test`.
