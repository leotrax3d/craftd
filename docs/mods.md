# Mods, plugins and modpacks (Modrinth)

craftd searches and installs from [Modrinth](https://modrinth.com) only (no CurseForge).

## Mods and plugins on a server

Open a server's **Mods** page. Everyone with `view` sees what was installed through craftd; searching, installing, updating and removing need the `settings` permission (the same one that guards `server.properties`; the file manager's `files` permission is not required).

- **Filtering:** results are limited to the server's loader and Minecraft version. Paper shows plugins (`paper`, `spigot`, `bukkit`) and installs into `plugins/`; Fabric, Forge and NeoForge show mods and install into `mods/`. **Vanilla** servers cannot load either, so the page only shows a hint. A server on `LATEST` or `SNAPSHOT` is resolved to the current version from Mojang's manifest.
- **Install:** the newest compatible release (or beta/alpha if there is no release) is downloaded. Its **required dependencies** (Modrinth `dependency_type = required`) are installed too, recursively, each in the newest version that fits the server's loader and Minecraft version, with the same checks as any download (host, file name, SHA-512, size). A mod without them would stop the server at startup (Fabric: "Incompatible mods found"). If one of them fails to download, everything installed by that request is removed again. A required dependency that does not exist for this server (no fitting version, not on Modrinth, or a file of that name is there already) does not block the install; it is shown as a warning. **Optional** dependencies are only listed.
- **Dependencies are tracked:** dependencies installed this way carry a *Dependency* badge. When you remove the last project that needs one, craftd offers to remove it as well (nothing is removed without confirmation).
- **Check dependencies** installs the missing required dependencies of projects that are installed already (for example from before craftd did this). It reads each installed version from Modrinth (at most 50 projects).
- **Update:** *Check for updates* looks for newer compatible versions (one Modrinth request per installed project, at most 50, cached for 10 minutes); *Update* downloads the new file and deletes the old one.
- **Remove:** deletes the file and forgets the project; unused auto-installed dependencies are offered for removal.
- Restart the server to load changes. Install, update and remove are written to the audit log.
- Installed projects are tracked in the database (project, version, file name, SHA-512). Files you add by hand are not tracked.

## Safety

- Only `https://api.modrinth.com/v2` is queried; files are only downloaded from `https://cdn.modrinth.com` (no redirects, no other hosts).
- The download must match the SHA-512 Modrinth lists for the file, otherwise it is discarded. Size limit: 256 MiB.
- File names must be plain `.jar` names (letters, digits, `. _ - + ( ) [ ]` and spaces). Files are written through craftd's symlink-safe file code: temporary file, verify, rename; an existing file is never overwritten by an install.
- craftd sends `User-Agent: craftd/<version> (github.com/leotrax3d/craftd)`. Search results are cached for 5 minutes, projects for 1 hour, version lists for 10 minutes. After an HTTP 429 craftd stops calling Modrinth for the time it asked for (default 60 s, at most 5 min); the UI shows a "try again in a minute" error.
- The only outgoing connections are Mojang (version list, player names) and Modrinth.

## Modpacks at server creation

In **Create server**, tick *Use a Modrinth modpack*, search, and pick a pack version. Only Fabric, Forge and NeoForge packs are offered (administrators only, like server creation). Server software and Minecraft version are taken from the pack. The container is created with the itzg variables `TYPE=MODRINTH`, `MODRINTH_MODPACK=<project id>`, `MODRINTH_VERSION=<version id>` and `VERSION=<Minecraft version>`; the itzg image downloads and installs the pack (and its loader) on first start, so the first start can take a while. See the [itzg documentation](https://docs.itzg.dev/types-and-platforms/mod-platforms/modrinth-modpacks/).

## Automatic updates

A user with Settings can enable daily updates per server in Mods. The default is off. The worker checks every five minutes for due, stopped servers. It checks up to 50 managed projects per run and reuses the manual compatibility and SHA-512 verification path. It skips non-release builds, versions without a newer publication timestamp and missing required projects. It checks server state and the enabling user's permissions again before installation. It never schedules a restart. Removing that user clears the preference.

Before any managed update, craftd copies the old JAR into mod-history under the panel data directory and verifies its SHA-512. A missing or changed file blocks the update. To revert the last version, stop the server and select Rollback next to the mod. This restores the saved JAR and version metadata, removes the newer JAR and disables automatic updates for the server. It does not undo changes made to worlds or configuration by a mod. Previous content-addressed JARs remain on disk until manually cleaned.

Schedule world backups separately. Keep the server stopped during updates and avoid concurrent file edits or restores. Review audit entries for changes and panel logs for skipped projects. A failed daily check is retried at the next daily interval.
