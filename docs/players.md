# Players: whitelist, ops and bans

Open a server's **Players** page (needs the `players` permission on that server).

- **Running server:** changes go through RCON (`whitelist add/remove`, `op`/`deop`, `ban`/`pardon`, `kick`) and apply immediately.
- **Stopped server:** craftd edits `whitelist.json`, `ops.json` and `banned-players.json` directly (atomic write, unknown fields are kept, symlinks are refused). Mojang's API (`api.mojang.com`) resolves the name to a UUID. The change applies when the server starts. This assumes an online-mode server (offline-mode UUIDs differ).
- **Sleeping server (autopause):** craftd does not wake it. The files are edited like on a stopped server; the paused server still holds its old lists in memory, so the change applies after `/whitelist reload` or a restart, and a later in-game change may overwrite it.
- **Starting/stopping/restarting/paused servers** refuse changes.
- **Online list:** each player has one-click buttons to make or remove OP, add or remove them from the whitelist, and kick them; an `OP` badge marks operators. The Whitelist list has a make/remove OP button per row too.
- **Name suggestions:** the name inputs suggest players who are online now, then those seen recently on this server (from the [statistics](statistics.md) sessions, last 30 names).
- Banned IP addresses are shown read-only.
- Player heads are loaded by the browser from `https://mc-heads.net/avatar/<uuid>/32` (craftd sets no CSP; no referrer is sent).
- Every add, remove and kick is written to the audit log.
