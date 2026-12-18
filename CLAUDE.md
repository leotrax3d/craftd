# CLAUDE.md — craftd

> Project name: **craftd** (always lowercase, like a Unix daemon).

craftd is a lightweight, self-hosted web panel for managing Minecraft servers.
It is an open-source alternative to Crafty Controller, licensed under **AGPL-3.0**.
Every Minecraft server runs in its own Docker container based on `itzg/minecraft-server`.
craftd ships as **one small binary / one Docker image** with the frontend embedded.

## Core principles (in priority order)

1. **Security first.** craftd has access to the Docker socket, which is effectively root on the host. Every endpoint needs auth and permission checks. Never trust user input.
2. **Lightweight.** Low RAM and CPU use at idle. No extra database container, no Node runtime in production. Target: the panel uses < 50 MB RAM at idle.
3. **Power-efficient.** Use itzg autopause/autostop by default so idle servers use nearly no resources.
4. **One-command install.** `docker compose up -d`, then a first-run setup wizard in the browser.
5. **Simple over clever.** Readable code is preferred over abstractions. No feature without a clear user need.

## Tech stack

### Backend (`/backend`)
- Rust (stable, edition 2021), `tokio` async runtime
- `axum` HTTP + WebSocket
- `bollard` Docker API client
- `sqlx` with **SQLite** (compile-time checked queries, migrations in `/backend/migrations`)
- `argon2` password hashing, session cookies (HttpOnly, Secure, SameSite=Strict), CSRF protection
- `totp-rs` for optional 2FA
- RCON client for server commands (own small module or `rcon` crate)
- `rust-embed` embeds the built frontend into the binary
- `tracing` for logging, `thiserror` / `anyhow` for errors
- `serde` for JSON; API types are exported to TypeScript with `ts-rs`

### Frontend (`/frontend`)
- React + TypeScript + Vite (built as static SPA)
- shadcn/ui + Tailwind CSS
- TanStack Query for server state, React Router
- `xterm.js` for the live console
- `react-i18next`, English + German from day one (no hardcoded UI strings)
- Mobile-friendly, dark mode default

### Runtime
- Minecraft servers: `itzg/minecraft-server` (Java edition; Vanilla, Paper, Fabric, Forge, NeoForge, Modrinth modpacks)
- Every managed container gets the label `craftd.managed=true` and `craftd.server_id=<uuid>`. craftd **only ever touches containers with these labels.**
- Server data lives in a bind mount under `CRAFTD_DATA_DIR/servers/<uuid>`.
- Multi-arch images: `linux/amd64` and `linux/arm64` (Raspberry Pi).

## v1.0 scope

1. **Core:** server list (status, players, CPU/RAM), create server (type, version, RAM, port), start/stop/restart/kill, live console via WebSocket (log stream + command input), log history
2. **Management:** whitelist, ops, bans, `server.properties` editor, file manager (browse, edit, upload, download, delete), restricted to the server's own directory
3. **Backups:** manual and scheduled backups (tar.zst), retention policy, restore, backup target directory configurable
4. **Modrinth:** search and install mods, plugins, and modpacks, filtered by loader and version
5. **Scheduled tasks:** per-server schedules for restarts, backups, and RCON commands; in-game announcements before a restart (e.g. 10 min / 1 min / 10 s warnings); auto-restart on crash
6. **Users & roles:** setup wizard for the first admin, roles (Admin, Moderator, Viewer), per-server permissions, optional TOTP 2FA, audit log

Out of scope for v1: Bedrock edition, native (non-Docker) servers, multi-node clusters, CurseForge, billing, tunnels/proxies for public access (the panel only shows ports; networking is the user's job).

## Target users

craftd must scale from a single Raspberry Pi to a small hosting setup. Design every feature with all of these in mind:
- **Homelabbers:** 1–5 servers on a Pi or mini PC, low power use matters
- **Friend groups:** non-technical friends co-manage servers, so the UI must be self-explanatory
- **Communities/networks:** many servers per instance
- **Small hosters:** servers for customers, so strict isolation between users

Keep the data model ready for the roadmap (e.g. an owner per server, resource limits as DB fields) even before the UI exists.

## Roadmap after v1

- Velocity/BungeeCord network support (proxy + backend servers as a group)
- Multi-tenant mode for hosters: customer accounts, resource quotas per user (RAM, CPU, disk, server count)
- Notifications (Discord webhook, ntfy, e-mail)
- Public REST API with API tokens
- Import from Crafty Controller

## Security rules (must follow)

- Every API route goes through auth middleware plus a permission check per server.
- **Path traversal:** all file-manager paths get canonicalized and must stay inside the server's data dir. Reject symlinks pointing outside.
- Docker calls are only allowed for containers with the `craftd.managed` label. Never expose raw Docker API access.
- No user input in shell commands. craftd never spawns a shell.
- Validate all inputs (server names, ports, RAM limits, versions) with explicit allowlists or ranges.
- Rate-limit login, lock out after repeated failures.
- Secrets (RCON passwords, session keys) are generated randomly and never logged or sent to the frontend.
- Upload size limits and file type checks for the file manager and mod uploads.
- When adding a dependency, prefer well-maintained crates/packages and mention it in the PR.

## Project structure

```
/backend          Rust crate (axum server)
  /src
    /api          route handlers, grouped by resource
    /auth         sessions, passwords, 2FA, permissions
    /docker       bollard wrapper, container lifecycle
    /rcon         RCON client
    /files        file manager (path-safe)
    /backups      backup + restore
    /scheduler    scheduled tasks (restarts, backups, commands, announcements)
    /modrinth     Modrinth API client
    /db           sqlx models + queries
  /migrations     sqlx migrations
/frontend         React app
  /src/components/ui   shadcn components (generated, do not hand-edit heavily)
  /src/features        one folder per feature (servers, console, files, backups, mods, users)
  /src/locales         en.json, de.json
/docs             user documentation
docker-compose.yml
Dockerfile        multi-stage: frontend build → Rust build → distroless/alpine runtime
```

## Commands

```bash
# backend
cd backend && cargo run              # dev server on :8080
cargo test
cargo clippy -- -D warnings
cargo fmt

# frontend
cd frontend && npm install
npm run dev                          # Vite on :5173, proxies /api to :8080
npm run build
npm run lint
npm run typecheck

# full image
docker build -t craftd .
docker compose up -d
```

## Conventions

- Code, comments, commit messages, and docs are in **English**. UI text goes through i18n (en + de).
- Conventional Commits (`feat:`, `fix:`, `docs:`, `refactor:`, `chore:`).
- API: REST under `/api/v1/...`, JSON, errors as `{ "error": { "code": "...", "message": "..." } }`. WebSockets under `/api/v1/ws/...`.
- Backend: no `unwrap()` / `expect()` outside tests and startup. Use proper error types.
- Frontend: functional components, hooks; no `any`; API types come from `ts-rs` output, never hand-written duplicates.
- Every new feature includes tests (Rust unit/integration tests; Vitest for frontend logic where useful).
- Keep the binary small: check `cargo bloat` before adding heavy dependencies.

## Before finishing a task

1. `cargo fmt && cargo clippy -- -D warnings && cargo test`
2. `npm run lint && npm run typecheck && npm run build`
3. New UI strings exist in both `en.json` and `de.json`.
4. Security rules above checked for the changed code.
5. Update `/docs` or README if behavior changed.
6. Summarize what changed and anything left open.

## Configuration (env vars)

| Variable | Default | Purpose |
|---|---|---|
| `CRAFTD_BIND` | `0.0.0.0:8080` | listen address |
| `CRAFTD_DATA_DIR` | `/data` | SQLite DB, server data, backups |
| `CRAFTD_BACKUP_DIR` | `CRAFTD_DATA_DIR/backups` | backup target directory |
| `CRAFTD_PUBLIC_URL` | – | needed for secure cookies behind a reverse proxy |
| `CRAFTD_LOG` | `info` | log level |
| `DOCKER_HOST` | unix socket | Docker connection |
