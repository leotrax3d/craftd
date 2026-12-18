# Release performance check

These figures are the baseline before the later passkey, alert, session and bundled license additions. Repeat the measurement for a new release before quoting its size.
Local x86-64 Linux, Rust 1.100.1 Alpine musl, locked dependencies, Vite 8.4.4. These measurements describe the panel alone. Game servers, a populated database, concurrent sessions and backup jobs require separate capacity.

| Metric | Measurement |
| --- | ---: |
| Idle RSS, three samples in KiB | 7,344 / 7,352 / 7,352 |
| Stripped release executable | 10,075,056 bytes |
| Local scratch image size from Docker inspect | 10,075,056 bytes |
| Main JS before route splitting, gzip | 237.22 kB |
| Main JS after route splitting, gzip | 226.14 kB |

Build the frontend with npm ci and npm run build, then use SQLX_OFFLINE=true cargo build --locked --release in backend on Alpine with musl-dev and gcc. The scratch measurement used the resulting executable and an empty /data directory, equivalent to the runtime stage. It excludes registry transfer overhead. The binary was run directly against the local Docker daemon using a fresh temporary data directory, with no game servers. After health and index requests, sample VmRSS in /proc/PID/status at ten-second intervals. This met the 50 MB target in the short idle test.

## Changes

- Account, audit, backup, player, server configuration, general settings and user pages load on demand. Initial gzip transfer fell 11.08 kB (4.7%). The console and code editor remain separate chunks. The main bundle still exceeds Vite's 500 kB uncompressed warning threshold.
- Serve embedded bytes through the Axum body conversion to avoid forcing borrowed assets into a newly allocated vector on every request.
- Mod checks share a ten-minute cache window. Empty servers skip the initial update check. Background updates run sequentially with a persisted daily deadline per server.

## Interpreting build profiles

The shipping profile uses size optimization, LTO, a single codegen unit and symbol stripping. Per-crate attribution from an unstripped development build is directional only. It cannot be added up to reproduce the stripped image size.

Running `cargo bloat --crates -n 12` on the development build without debug info attributed 9.4% of .text to std, 8.8% to craftd, 5.6% to Tokio, 4.7% to rustls and roughly 3.6% each to serde_json, Axum and sqlx_sqlite. 11.6% was unattributed. These estimates concern executable code, not heap usage. Retain TLS and database safeguards. The largest separately loaded browser features were the console (about 86 kB gzip) and editor (about 99 kB gzip).
