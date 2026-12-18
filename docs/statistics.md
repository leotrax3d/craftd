# Statistics

Per-server charts at `/servers/<id>/stats` (link on the server card):
players, TPS and tick time, CPU, memory, network, disk, an uptime bar,
playtime per player and an activity heatmap. Needs the View permission.

## What is sampled

Every 30 seconds, for servers that are awake:

| Value | Source |
|---|---|
| Players, names | RCON `list` (server list ping as fallback) |
| TPS, tick time | Paper: `tps`, `mspt`. Others (Fabric, Forge, NeoForge, vanilla 1.20.3+): `tick query`. Empty where the server has neither command |
| CPU, memory, network | one Docker stats request |
| Disk | size of the server directory, every 15 minutes |

Sleeping (autopause), stopped and crashed servers only record their state.
Nothing is sent to them, so a sleeping server is never woken.

RCON uses one long-lived connection per awake server, shared with the console, player lists, schedules and backups. It is opened on first use, reopened with backoff after a drop, and closed when the server stops or sleeps (or after 5 minutes unused). The Minecraft log therefore shows a single `RCON Client ... started` line instead of one every 30 seconds.

## Storage

All data is in the SQLite database and downsampled in the background:

| Resolution | Kept |
|---|---|
| 30 s | 48 hours |
| 5 min (average, peak) | 30 days |
| 1 h (average, peak) | 1 year |

The range selector picks the resolution automatically.

## Players

Joins and leaves are derived from the sampled player names, so times are
accurate to about 30 seconds and a visit shorter than that can be missed.
Sessions end when the server stops or falls asleep. Playtime is kept for a
year. The heatmap shows the average number of players per weekday and hour
over the last four weeks, in the browser's time zone.

## API

- `GET /api/v1/servers/{id}/stats?range=1h|24h|7d|30d|1y`
- `GET /api/v1/servers/{id}/stats/players?range=...&tz_offset=<minutes east of UTC>`
