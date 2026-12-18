# Backups

Open a server's **Backups** page (needs the `backups` permission on that server) or the global **Backups** page in the sidebar, which lists every backup you may see.
A backup is a `.tar.zst` archive of server files. Archives live in a per-server subfolder of the backup directory, outside the file manager's reach, and are tracked in craftd's database.

## Creating a backup

- **Back up now** starts a backup in the background; progress (phase and bytes) is shown while it runs.
- Running and awake server: craftd sends `save-off` and `save-all flush` over RCON, archives the folder, and **always** sends `save-on` afterwards, also when archiving fails. Players are not kicked.
- Sleeping (autopaused) or stopped server: the folder is archived directly. craftd never wakes a server for a backup. If a player wakes it while the backup runs, the backup may be slightly inconsistent; the page warns about it.
- Symbolic links, FIFOs, sockets and device files are skipped; links are never followed. Large files are streamed, and the work runs on a separate thread at low CPU priority.
- Only one job per server, and at most two jobs across the whole instance; others are refused as busy.

## Schedule and retention

Backup schedules are one kind of schedule, managed on the server's **Backups** page (and on its **Schedules** page): daily at HH:MM, weekly on a day and time, every N hours, or a cron expression. Each schedule has an IANA time zone, so it follows daylight saving time. A server has one backup schedule. See [scheduling.md](scheduling.md) for time zones, missed runs and the run history. A schedule that cannot start (server busy or not ready) is retried after 5 minutes.

**Keep last N** deletes the oldest scheduled backups beyond N after each scheduled backup. Manual backups are never deleted automatically. Failed backups do not count towards N. The `backups` permission also covers backup schedules.

### Scheduled backup exclusions

On the server's **Backups** page, enter one path relative to the server directory per line. For example, `logs` skips that directory and its contents, and `cache/index.json` skips that exact file. Manual backups ignore these exclusions. Restoring a scheduled backup replaces the server directory with the files in the archive, so excluded files will be absent after the restore.

## Restore

Restoring needs an explicit confirmation. craftd stops the server, extracts the archive into a fresh temporary folder, swaps it atomically with the current data, and keeps the previous data as a safety copy until the swap succeeded. You can start the server again afterwards. You need free disk space for the current data and the extracted copy at the same time.

Archives are never trusted: absolute paths, `..`, backslashes, links, devices, duplicate entries and entry names that are not valid UTF-8 are refused, and entry count and total size are limited. Nothing is unpacked by `tar` itself.

## Download and delete

Downloads are streamed. Deleting a backup removes its archive file. Deleting a server together with its data also removes its backups.

## Backup directory

Order of precedence: the admin setting on the **Backups** page, then `CRAFTD_BACKUP_DIR`, then `CRAFTD_DATA_DIR/backups`. The path must be absolute, contain no `.`/`..` segments, be writable, and not lie inside `CRAFTD_DATA_DIR/servers`. Each backup remembers its own path, so changing the directory does not orphan old backups. In Docker, mount the directory as a volume so backups survive container recreation (ideally on a different disk than the servers).

All actions (create, delete, download, restore, schedule change, directory change, failures) are written to the audit log.
