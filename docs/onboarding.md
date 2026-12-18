# New server wizard

**Servers → Create server** opens an eight-step wizard (administrators only). Every step has defaults; **Skip to summary** keeps them. Nothing is created until the last step.

| Step | Sets |
|---|---|
| Basics | Name, description (MOTD with Minecraft color codes, `&a` or `§a`, live preview), icon |
| Software | Vanilla, Paper, Fabric, Forge, NeoForge or a Modrinth modpack, and the version |
| World | World name, seed, type, structures, optional world ZIP |
| Gameplay | Game mode, difficulty, PvP, max players, hardcore, and similar |
| Access | Online mode, whitelist, operators and whitelisted players (looked up at Mojang) |
| Resources | Memory, port, autopause, start automatically (now, and again after a host or craftd restart) |
| Automation | Daily backup (with retention), daily restart with in-game warnings |
| Summary | Review, accept the Minecraft EULA, create |

After creating, the server page shows the progress (pulling image, first start).

## What is written before the first start

craftd writes `server.properties`, `ops.json`, `whitelist.json` and `server-icon.png` into the server directory before the container exists, so the first start already uses them. Only values that differ from the Minecraft defaults are written. The managed keys (`server-port`, `rcon.*`, `enable-rcon`, `query.port`) are never written from the wizard. Existing files are never overwritten on a later start: the itzg image only sets properties for environment variables, and craftd sets none for these.

- **Operators and whitelist:** up to 20 names per list, case-insensitive duplicates are dropped, operators are also whitelisted when the whitelist is on. In online mode UUIDs come from Mojang (a name that does not exist is rejected); in offline mode they are the offline UUIDs the server itself computes (`OfflinePlayer:<name>`).
- **World ZIP:** uploaded to the server directory and unpacked by craftd. The ZIP needs a `level.dat` at its top level or in one single folder. The folder is renamed to the chosen world name.
- **Schedules:** created through the normal schedule API after the server exists (see [scheduling](scheduling.md)).

## Server icon

Pick one of 12 presets or upload an image. craftd detects PNG, JPEG or WebP by content (not by name), takes the center square and scales it to 64×64, which is what Minecraft shows in the server list. Maximum upload size is 1 MiB, image sides 16 to 4096 px.

The icon can be changed later on the server's **Settings** page (needs the `settings` permission). A change applies after the next restart. API:

- `GET /api/v1/servers/{id}/icon` (view)
- `PUT /api/v1/servers/{id}/icon` raw image body (settings)
- `DELETE /api/v1/servers/{id}/icon` (settings)

Changes are written to the audit log (`server.icon_update`, `server.icon_remove`). The server list shows the icon on each server card.

## Player lookup

`GET /api/v1/minecraft/players/{name}` (administrators) resolves a Minecraft name to its profile; the wizard uses it to check names in online mode.
