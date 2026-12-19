# World and player tools

On a server’s overview, open **Chunky** to enter the world or dimension, center coordinates and radius in blocks. Start, pause, resume or cancel generation and see the plugin’s current progress through RCON. Install a compatible Chunky mod or plugin first. In the server creation wizard, **Software** offers compatible Chunky, spark, Lithium and FerriteCore releases from Modrinth. Installation finishes before the first start. Recent Paper versions include spark.

Administrators can use **Clean unused chunks** in the same panel. craftd first saves a full backup. Chunky then removes chunks with zero inhabited ticks outside the selected square. This needs a Chunky build with the `inhabited` trim filter and English console output. Keep players off the server during the operation, check the Chunky output in the console and fully restart the server after completion. Chunks where commands placed structures can still have zero inhabited ticks.

The **Map** can display top-down terrain from the saved Overworld, with live player positions when RCON is available. The map uses the block palette and height shading from saved Anvil chunks. Unwritten chunks and unsupported region encodings appear blank. Switch to the chunk grid to see which areas are generated.

Use **Import server** on the server list to create a server from a ZIP of an existing Java server folder. Include `server.properties`, the configured world folder with `level.dat`, and any mods, plugins, and configuration. Files may be at the archive root or inside one top-level folder. Select the same Minecraft version and server software as the original. craftd assigns a new container, port and RCON credentials. The new server starts stopped.

On **Players**, open a saved inventory by player name while the server is stopped. Normal inventory slots, armor, off hand and the ender chest can be edited with the `players` and `console` permissions. Edits replace the player file atomically, preserve other NBT fields and reject stale edits. Modern Java player files and legacy namespaced item stacks are supported.

Use **Temporary moderation** to set a duration in minutes. Offline bans use Minecraft’s native expiry. Live temporary bans and mutes use EssentialsX, including when a mute is lifted early. Install EssentialsX on the running server before using those actions.

On **Statistics**, **Sleep and wake history** lists the latest observed transitions in the selected range. Times are based on the 30-second statistics samples. A transition that happens between samples or while craftd is offline can be missed.
