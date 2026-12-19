# Schedules and crash handling

Open a server's **Settings → Schedules**. Each server can have up to 20 schedules of three kinds:

| Kind | What it does | Permission needed to manage it |
|---|---|---|
| Restart | Restarts the server, optionally announcing it in chat | `settings` |
| Command | Sends an RCON command (validated like console commands, no leading `/`) | `settings` |
| Backup | Creates a backup, applies its own retention and can restart a running server when the backup finishes successfully without a warning | `backups`, and `settings` for the restart option |

Users only see and change the kinds their permission covers. Administrators can do everything. Creating, changing, deleting and running a schedule is written to the audit log (runs only when they did something: success or failure, not skipped or missed).

## When a schedule runs

- **Daily**: every day at HH:MM. **Weekly**: on a weekday at HH:MM. **Every N hours**: N × 3600 real seconds after the last start (1 to 720 hours).
- **Expert (cron)**: a standard five-field expression (`minute hour day-of-month month day-of-week`), checked with the `croner` crate. Runs must be at least 30 minutes apart for restarts, 10 minutes for backups and 1 minute for commands.
- Every daily, weekly and cron schedule has an IANA time zone (for example `Europe/Berlin`). The UI preselects the browser's zone; the server validates it. The time zone database is built into craftd.
- **Daylight saving time**: a time that does not exist (spring forward, 02:30 on the change day) runs shifted by the length of the gap (03:30). A time that exists twice (fall back) runs once, at the first occurrence.
- **Interval schedules** use elapsed time and ignore the zone.

Schedules are stored in SQLite and loaded when craftd starts. **Runs that were due while craftd was not running are not made up.** They are recorded as "missed" in the history, and the schedule continues with its next regular time. A run that craftd could only start more than two minutes late is treated the same way.

## Restarts

- The server is only restarted if it is running. A **sleeping** (autopaused) or stopped server is **skipped**, and so are its announcements. Sleeping servers are not woken up for a restart. A server that is starting or stopping is skipped as "busy".
- With **Announce the restart in chat** enabled, craftd sends a `tellraw` message to all players 10 minutes, 1 minute and 10 seconds before the restart. The three texts can be edited per schedule (up to 200 characters; empty uses the default). New schedules are prefilled with the default texts in the UI language. An announcement that craftd could not send on time (for example because it was restarted) is dropped rather than sent late.
- Commands and the announcements go through RCON; if RCON is not reachable the run is recorded as failed.

## Run history

Each schedule keeps its last 10 runs with time, result (done, failed, skipped, missed) and a short message. Skipped and missed runs are not audit-logged.

## Crash handling

craftd watches the Docker event stream (no polling, so it costs nothing while idle) for managed containers:

- A container that exits **unexpectedly with a non-zero exit code** is a crash. Exit code 0 (for example `stop` typed in the console, or itzg's autostop) is not a crash, and neither is a stop made through craftd (stop, restart, kill, delete, restore).
- With crash handling enabled (default), craftd restarts the server after a short delay, **at most 3 times within 10 minutes**. Both numbers can be changed per server under Settings → Schedules (1 to 20 attempts, 1 to 1440 minutes; needs the `settings` permission).
- When the limit is reached, craftd gives up, records the crash in the audit log and shows the status **Crashed** until someone starts the server manually. Starting it clears the status.
- craftd also **stops the container** when it gives up, so the limit holds even if Docker restarts it on its own (containers created by old craftd versions had a Docker restart policy; craftd switches it off on every exit and at startup). The last relevant log lines (for example `Incompatible mods found!` with the missing dependencies) are stored as the crash reason and shown on the server card while the status is Crashed.
- The attempt counter is kept in memory, so it starts fresh when craftd restarts.
- Servers are created with the Docker restart policy `no`. craftd also switches the policy off for existing containers, so Docker and craftd never restart a server at the same time. As a consequence, servers do not start by themselves when the host reboots.

## API

All routes need an authenticated session and a permission on the server:

- `GET /api/v1/servers/{id}/schedules` returns the schedules the user may see, the kinds they may manage and the crash settings.
- `POST /api/v1/servers/{id}/schedules`, `PUT` and `DELETE /api/v1/servers/{id}/schedules/{schedule_id}`
- `PUT /api/v1/servers/{id}/crash-policy`

This replaces the former `/backups/schedule` endpoints. Existing backup schedules were migrated: a stored whole-hour UTC offset became an `Etc/GMT±N` zone (it does not follow daylight saving time until you pick a real zone), other offsets became UTC with the time shifted accordingly.

## Start automatically

After craftd or the host restarts, craftd starts the servers that were running before. Toggle **Start automatically** per server under Settings → General (default on; needs `settings`).

- craftd remembers per server whether it is supposed to run: set whenever the container starts, cleared when someone stops or kills it through craftd, when it exits cleanly (`stop` in the console) and when craftd gave up restarting it after crashes. A crash that is still being restarted keeps it.
- At startup the servers that are stopped but supposed to run are started one after the other, 8 seconds apart, so a small host is not hit by all JVMs at once. Each start is written to the audit log without a user ("Started automatically"). Servers that are running, asleep, being restored or backed up, or marked Crashed are left alone. If Docker is not reachable yet, craftd retries for about two minutes.
- Containers that stop together with the host are not treated as crashes or stops (craftd ignores exits once it received SIGTERM/SIGINT). On the first start after an upgrade, servers that are running at that moment are recorded as supposed to run.
