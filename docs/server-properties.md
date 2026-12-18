# server.properties editor

Open a server's **Settings** page (needs the `settings` permission on that server).

- **Game settings:** common options as a typed form (switches, ranges, choices) with descriptions. Values are validated by the server, e.g. `view-distance` 3 to 32, `level-name` is a plain folder name.
- **Other properties:** every key craftd has no form for is kept and can be edited as key/value. Keys use letters, digits, `.`, `_`, `-`; values are a single line.
- **Managed by craftd:** `server-port`, `rcon.port`, `rcon.password`, `enable-rcon` and `query.port` are locked. They are never shown (the RCON password is never sent to the browser) and the API refuses to change them, because the panel and the container's port mapping depend on them.
- Saving shows a "restart required" notice: the server reads the file only at start. Every save is written to the audit log with the names of the changed keys (never values).

The [new server wizard](onboarding.md) pre-fills many of these keys (and `ops.json`, `whitelist.json`, `server-icon.png`) before the first start.

## How the file is edited

craftd edits `server.properties` directly (atomic write, symlinks are refused, owner and mode are kept). Comments, blank lines, key order and every line you did not change stay exactly as they are. Changed entries are written as `key=value` with non-ASCII characters as `\uXXXX`, which all Minecraft versions read. Edit a stopped server when possible: a running server can rewrite the file itself (for example when `/whitelist on` is used) and would overwrite a change made in between.

## Does the itzg image overwrite my edits?

The `itzg/minecraft-server` image only writes a property on start if a matching environment variable is set (for example `MOTD` writes `motd`). craftd creates containers without such variables for the fields in this editor, so **your edits persist across restarts**. What the image does set on every start:

| Property | Why |
|---|---|
| `enable-rcon`, `rcon.password` (`rcon.port`) | craftd's RCON access (locked in the editor) |
| `max-tick-time` | Set to `-1` while autopause is on (so the watchdog does not kill the paused server). Editing it in "Other properties" has no lasting effect then. |

If you add your own environment variables to a container (e.g. `MOTD`, `DIFFICULTY`), the image overrides the matching property on every start and the editor value is replaced.

## RAM and port

Stop the server, open **Settings → RAM & port** and save the desired memory (0.5–32 GB), host port (1024–65535) and automatic sleep setting. Both settings and control permissions are required. The panel replaces the stopped Docker container and keeps its mounted server directory. Start it again after saving. Check host port availability and firewall rules before sharing the new address. The port check only detects ports reserved by other craftd servers.
