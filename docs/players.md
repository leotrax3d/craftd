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

## Online inventory

Use the backpack next to an online player to inspect 27 storage slots and nine hotbar slots. The symbols indicate item categories. Select a slot for its full item ID. Refresh to see changes made in game. Viewing requires the players permission. Editing also requires console permission.

On Java servers supporting the vanilla `data get entity` and `item replace` commands, enter an item ID and a quantity from 1 to 64 within the item's stack limit. Replacing a stack creates a fresh item and removes enchantments, names and other custom data. Clearing or replacing occupied slots requires confirmation. No offline files, armor or ender chests are edited.

craftd checks the slot revision before sending the command, logs the attempted change and reads the inventory again to check the result. These are separate RCON calls. Ask the player to pause inventory changes while editing. If the connection drops or the server rejects an edit, refresh before retrying.

For saved inventories and time-limited sanctions, see [World and player tools](world-tools.md).
