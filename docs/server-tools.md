# Server tools

## Players and map

The backpack button on the Players page opens an online player's profile. The main inventory is editable with console access. Ender chest slots are read-only. Recently seen players also have a statistics view. Play time and deaths come from the world's last saved Java statistics using the server's user cache or offline UUID. A dash means no data was available. A server may save changes only periodically.

With player management access, open **World map** on the server card. The map shows generated overworld chunks from the region headers in a 3 × 3 region window around the selected position. It does not render terrain textures. Click to center, use +/− to zoom, or select a player to jump to their position. Every 15 seconds the open map requests the first 32 names from the online list and checks overworld positions over RCON. Servers with custom commands or nonstandard storage layouts may omit points or chunks.

## Worlds and copies

Administrators can view the configured seed and request the live seed when the server is awake. For a random seed use the live result. Stop the server before importing, exporting or copying a world. Keep an independent backup first.

- Export includes the active main world directory, including player data. Store the ZIP privately. Separately stored Paper dimensions, plugins and other directories require a full server backup.
- Import accepts a trusted ZIP containing `level.dat` at its root. The upload limit, 20,000 archive entry limit, 4 GiB extracted size limit and ZIP safety checks apply. Extraction and validation happen before switching the world name. The old directory stays in place. To switch back, set **World → level-name** to its previous value while stopped. Checking for level.dat does not guarantee version compatibility or validate data packs.
- **Clone & templates** creates a stopped server with a new name, port, identity and RCON secret. It copies software, version, memory, sleep and known gameplay settings. It can copy the main world. It excludes custom properties, plugins, mods, modpacks, access lists, schedules and backups. Install required mods before starting a copy. Wait for setup to finish before leaving the page. A failed copy may leave a partially configured stopped server for review.
- Templates are stored per account in this browser. They capture settings only. A template with the same server name is replaced when saved again.

## Versions and undo

Stop the server and take a complete backup before any version or software change. Under **Settings → RAM, port & software** an admin can change the version and software of a server without a managed modpack. craftd checks for a completed manual backup from the last hour. A recent backup may still predate your last changes. Verify it and check mod compatibility separately. Changing the container configuration does not migrate files between server types. Downgrading a world can corrupt it.

Change history retains the last 50 previous configurations for RAM, host port, sleep, version and software. Restore values into the form, review and save. This creates a new revision. For a world rollback, separately restore the matching backup before starting. Inventory edits and arbitrary file changes are outside this history.

## Console and performance

Search or filter the last 5,000 buffered lines. Category choices are saved locally per server. Routine RCON connection messages start hidden. Warnings, block corrections and command responses have separate switches. Show all resets the display. The raw Docker logs are unchanged.

Statistics flags intervals below 18 TPS or above 50 ms per tick. The hints compare simultaneous CPU and memory measurements. They indicate where to investigate and do not establish the cause of lag.

## Panel settings

An administrator can enable a Discord webhook for crashes, automatic crash restarts and failed backups. Saving sends a test. Server names and event types go to Discord. Protect the panel database and its backups as they contain the webhook URL. Delivery is best effort. The worker polls every 30 seconds, retries while running and starts from the current audit position after a panel restart.

Accent color, background and inventory textures are local to the browser. Import a trusted Java client JAR or a resource ZIP you may use. Only matching item and block PNGs are kept in IndexedDB. No Minecraft textures ship with craftd. Animated, layered or model-based items may look different or show a category symbol. Remove local textures on shared devices.

Install the web app with the browser install command, or Share → Add to Home Screen on iOS. Use HTTPS or localhost. The app requires connectivity for server actions. The service worker offers a reconnect page and does not cache API responses.
