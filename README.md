<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" alt="craftd" width="320">
  </picture>
</p>

<p align="center"><strong>A lightweight, self-hosted Minecraft server panel, written in Rust.</strong></p>

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

<p align="center">
  <a href="https://github.com/leotrax3d/craftd/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leotrax3d/craftd/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-dea584?logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="License: AGPL-3.0" src="https://img.shields.io/badge/license-AGPL--3.0-blue"></a>
  <a href="https://github.com/leotrax3d/craftd/pkgs/container/craftd"><img alt="GHCR image" src="https://img.shields.io/badge/ghcr.io-leotrax3d%2Fcraftd-2ea44f?logo=docker&logoColor=white"></a>
</p>

craftd manages Minecraft servers from your browser. Every server runs in its own
Docker container based on [`itzg/minecraft-server`](https://github.com/itzg/docker-minecraft-server),
and craftd itself ships as a single small image with the web UI embedded. No extra
database container and no Node runtime: craftd is **written in Rust** (axum, tokio,
bollard) and runs as a single binary with SQLite, built to
stay out of the way on anything from a Raspberry Pi to a small hosting box.

<p align="center">
  <img src="docs/assets/screenshots/03-servers.png" alt="Server list" width="860">
</p>

## Features

**Servers and console**
- Create servers (Vanilla, Paper, Fabric, Forge, NeoForge, Modrinth modpacks) in a step-by-step wizard: description, icon, world, gameplay, operators, whitelist, resources and automation ([docs](docs/onboarding.md))
- Start, stop, restart and kill; live status, players, CPU and RAM in the server list
- Live console over WebSocket with log history and command input (RCON)
- Autopause by default: idle servers are suspended and use almost no resources

**Management**
- Whitelist, operators and bans, plus a `server.properties` editor ([docs](docs/players.md), [docs](docs/server-properties.md))
- File manager: browse, edit, upload, download, delete and unzip, confined to the server's own directory ([docs](docs/files.md))

**Backups and schedules**
- Manual and scheduled `.tar.zst` backups with per-schedule retention and one-click restore ([docs](docs/backups.md))
- Complete server ZIP import, Chunky controls, rendered terrain and saved player inventory editing ([docs](docs/world-tools.md))
- Per-server schedules for restarts, backups and RCON commands, with in-game announcements before restarts and automatic restarts after crashes, and automatic start after a restart ([docs](docs/scheduling.md))

**Statistics**
- Per-server charts for players, TPS, CPU, memory, network and disk, with uptime, playtime per player and an activity heatmap ([docs](docs/statistics.md))

**Modrinth**
- Search and install mods, plugins and modpacks filtered by loader and version, with manual and optional automatic updates ([docs](docs/mods.md))

**Users and security**
- First-run setup wizard, roles (Administrator, Moderator, Viewer) and per-server permissions
- Passkey login, individual session revocation and optional TOTP with backup codes
- Audit log, login rate limiting and account lockout, CSRF protection
- English and German UI, dark mode by default, usable on mobile

## Screenshots

Screenshots show the German interface with example data.

| Mods | Players |
|---|---|
| ![Mod updates](docs/assets/screenshots/08-server-mods.png) | ![Players](docs/assets/screenshots/10-server-players.png) |
| **File manager** | **Schedules** |
| ![Files](docs/assets/screenshots/05-server-files.png) | ![Schedules](docs/assets/screenshots/07-server-schedules.png) |
| **Statistics** | **Account** |
| ![Charts](docs/assets/screenshots/09-server-stats.png) | ![Account](docs/assets/screenshots/16-account.png) |

## Requirements

- Docker with Compose, on Linux `amd64` or `arm64` (including Raspberry Pi)
- Access to the Docker socket for craftd (see [Security model](#security-model))
- Outbound internet for pulling images and Mojang's version manifest

## Install with an AI assistant

Paste this prompt into a coding assistant with access to your Linux Docker host.

> Install craftd from https://github.com/leotrax3d/craftd on this Linux host. Check Docker Compose v2 and Python 3.9+, inspect install.py and docker-compose.yml, then run sudo python3 install.py --local from a fresh checkout. Preserve existing installations, keep port 8080 on loopback and verify /api/v1/health. Give me the setup URL so I can create my own admin account.

## YOLO installation

From a trusted checkout on a fresh Linux Docker host with Compose v2 and Python 3.9+, run one command.

```sh
sudo python3 install.py --local
```

Open http://localhost:8080 and create the administrator. This builds the checkout locally and gives the panel Docker socket access. For GitHub installations and automatic updates install Sigstore Cosign on the host. For a published signed stable release use `sudo python3 install.py` instead. Add `--auto` to opt into daily updates on systemd hosts. Administrators can update with one click in Settings on systemd-managed installations and with the included Docker Compose worker. The update worker verifies the signed release and rolls back on failure. See [installation, release notifications and recovery](docs/updates.md).

## Quick start

```yaml
# docker-compose.yml
services:
  craftd:
    image: ghcr.io/leotrax3d/craftd:latest
    container_name: craftd
    restart: unless-stopped
    ports:
      - "8080:8080"
    environment:
      CRAFTD_DATA_DIR: /data
      # Host path mounted at /data below. Server containers bind-mount their
      # files from here, so it must be the real path on the Docker host.
      CRAFTD_HOST_DATA_DIR: /srv/craftd
      # Server containers join this network so craftd can read player counts.
      CRAFTD_DOCKER_NETWORK: craftd
      # URL you open craftd at. Required for login over plain HTTP
      # (e.g. http://192.168.1.10:8080) and behind a reverse proxy.
      # CRAFTD_PUBLIC_URL: https://craftd.example.com
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
      - /srv/craftd:/data

networks:
  default:
    name: craftd
```

```bash
docker compose up -d
```

Open `http://<host>:8080`. If you reach the panel over plain HTTP, set
`CRAFTD_PUBLIC_URL` to exactly that URL, otherwise the browser will not keep the
session cookie. The repository's [`docker-compose.yml`](docker-compose.yml) also
contains a `build:` entry to build the image yourself.

**First-run setup wizard:** on first start craftd asks you to create the first
administrator account. Afterwards the wizard is disabled; further users are created
by administrators on the Users page.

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


## Reverse proxy

Set `CRAFTD_PUBLIC_URL` to the external URL and `CRAFTD_TRUSTED_PROXY` to your
proxy's address or network, so craftd logs real client IPs for rate limiting and
the audit log. The console uses a WebSocket under `/api/v1/ws/`, so the proxy must
pass upgrade requests (Caddy and Traefik do this automatically).

**Caddy**

```caddyfile
craftd.example.com {
    reverse_proxy craftd:8080
}
```

**Traefik** (labels on the craftd service)

```yaml
labels:
  - traefik.enable=true
  - traefik.http.routers.craftd.rule=Host(`craftd.example.com`)
  - traefik.http.routers.craftd.entrypoints=websecure
  - traefik.http.routers.craftd.tls.certresolver=letsencrypt
  - traefik.http.services.craftd.loadbalancer.server.port=8080
```

**Nginx**

```nginx
server {
    listen 443 ssl;
    server_name craftd.example.com;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }

    location /api/v1/ws/ {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 1h;
    }

    client_max_body_size 100m;  # match CRAFTD_MAX_UPLOAD_MB
}
```

Example environment: `CRAFTD_PUBLIC_URL=https://craftd.example.com` and
`CRAFTD_TRUSTED_PROXY=172.18.0.0/16` (the Docker network of the proxy). Minecraft
traffic itself is not proxied by craftd: players connect to the server's published
port directly.

## Security model

craftd needs the Docker socket, which is effectively root on the host. Treat access
to the panel accordingly.

- Every API route requires authentication and a per-server permission check.
- craftd only touches containers labelled `craftd.managed=true` with a matching
  `craftd.server_id`, and never exposes the raw Docker API.
- File-manager paths are canonicalized and confined to the server's directory;
  symlinks pointing outside are rejected.
- craftd never spawns a shell. Inputs are validated against allowlists and ranges.
- Passwords use Argon2; session cookies are `HttpOnly`, `Secure` and `SameSite=Strict`;
  secrets such as RCON passwords are random and never sent to the browser.

Recommendations:

- Do not expose the panel to the internet without HTTPS or a VPN.
- Back up `CRAFTD_DATA_DIR/craftd.db` together with `totp.key`; without the key,
  2FA users cannot sign in until an administrator resets their 2FA.
- Keep craftd's port reachable only through your reverse proxy when
  `CRAFTD_TRUSTED_PROXY` is set.

## Comparison with Crafty Controller

A brief, non-exhaustive comparison based on each project's documented design.
Crafty is a mature project with features craftd does not have; check its
documentation for current details, and corrections are welcome.

| | craftd | Crafty Controller |
|---|---|---|
| License | AGPL-3.0 | GPL-3.0 |
| Server runtime | One Docker container per server (`itzg/minecraft-server`) | Processes run directly by Crafty (also available as a Docker image) |
| Implementation | Rust single binary, SQLite, embedded UI | Python |
| Editions | Java only | Java and Bedrock |
| Autopause for idle servers | Default | Not a built-in default (unverified) |
| Backups, schedules, file manager, roles, 2FA | Yes | Yes |
| Maturity and ecosystem | New | Established, larger community |

## Documentation

- [Legal and privacy checklist for German and EU operators](docs/recht.md)

- [Passkeys, active sessions, crash and disk alerts](docs/account-and-alerts.md)

- [Installation and updates](docs/updates.md)
- [Release security review](docs/security-review.md)
- [Performance measurements](docs/performance.md)
- [Schedules](docs/scheduling.md)
- [Mods and plugins](docs/mods.md)
- [Worlds, profiles, cloning, console filters, Discord and app installation](docs/server-tools.md)
- [Statistics](docs/statistics.md)

- [Backups](docs/backups.md)
- [File manager](docs/files.md)
- [Players: whitelist, ops, bans](docs/players.md)
- [server.properties editor](docs/server-properties.md)

## Operations reference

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
  `MAX_TICK_LAG=-1`, `NET_RAW` capability for the wake-up listener). The
  image gives `knockd` its raw-socket right as a file capability, which the
  kernel ignores under `no-new-privileges`, so containers with autopause run
  without that option (and without any other added or dropped capability);
  servers without autopause keep it.
- Containers created by an older craftd are replaced by a current one the next
  time you start or restart the server (checked via the `craftd.config`
  label); the server's files stay untouched.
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
  its Docker network address, over one shared connection per server (opened
  lazily, reconnected on drops, closed when the server stops or sleeps; see
  `backend/src/rcon/pool.rs`). They must be 1-1000 bytes without control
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
  reached the last list is served. Admin browsers check GitHub for releases. Player avatars and project icons can contact third parties.
- **Modrinth** (mods, plugins, modpacks): see [docs/mods.md](docs/mods.md). craftd
  also connects to `api.modrinth.com` and `cdn.modrinth.com` when you use the
  Mods page, pick a modpack or enable automatic mod updates.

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

Requirements: Rust (stable), Node.js, Docker. See [`CLAUDE.md`](CLAUDE.md) for conventions.

```bash
# backend (dev server on :8080)
cd backend && cargo run
cargo test && cargo clippy -- -D warnings && cargo fmt

# frontend (Vite on :5173, proxies /api to :8080)
cd frontend && npm install
npm run dev
npm run lint && npm run typecheck && npm run build

# full image
docker build -t craftd . && docker compose up -d
```

Two generated artifacts are committed:

- `backend/.sqlx/`: sqlx query metadata, so the backend builds without a
  database. After changing a query or migration, regenerate it from `backend/`
  (or use `cargo sqlx prepare -- --all-targets` from `sqlx-cli`):
  ```bash
  rm -f /tmp/dev.db && cat migrations/*.sql | sqlite3 /tmp/dev.db
  rm -rf .sqlx/* && DATABASE_URL=sqlite:/tmp/dev.db SQLX_OFFLINE_DIR=$PWD/.sqlx cargo check --all-targets
  ```
- `frontend/src/api/types/`: TypeScript API types generated by `ts-rs` when
  running `cargo test`.

## Roadmap

- Velocity/BungeeCord network support (proxy and backend servers as a group)
- Multi-tenant mode for hosters: customer accounts and resource quotas
- Notifications (Discord webhook, ntfy, e-mail)
- Public REST API with API tokens
- Import from Crafty Controller

Out of scope for v1: Bedrock edition, native (non-Docker) servers, multi-node
clusters, CurseForge, billing, and tunnels or proxies for public access.

## Contributing

Read the [contribution guide](CONTRIBUTING.md) and [security policy](SECURITY.md).

Issues and pull requests are welcome. Please use Conventional Commits, include
tests with new features, and run the checks listed under [Development](#development)
before opening a PR. Security issues should be reported privately to the maintainers.

## License

[AGPL-3.0](LICENSE)
