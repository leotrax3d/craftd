# Installation and updates

Use a trusted checkout on a fresh Linux Docker host with Compose v2 and Python 3.9+. Inspect install.py and docker-compose.yml first. The installer uses the local Docker socket and needs root access. It refuses to overwrite an existing /opt/craftd or /srv/craftd.

| Command from the repository root | Result |
| --- | --- |
| `sudo python3 install.py --local` | Build this checkout as 0.0.0 and start it without a published release |
| `sudo python3 install.py` | Pull the latest stable GitHub release from GHCR |
| `sudo python3 install.py --auto` | Install the release and enable daily updates with systemd |

Open http://localhost:8080 on the host. For remote setup use `ssh -L 8080:127.0.0.1:8080 user@host` and open that URL on your workstation. The generated Compose file binds only to loopback. For public access set CRAFTD_PUBLIC_URL in /opt/craftd/compose.yaml, configure HTTPS as described in the README and recreate the panel with Compose. Keep the port local when the proxy is on the same host.

## Panel releases

Install [Sigstore Cosign](https://docs.sigstore.dev/cosign/system_config/installation/) on the Docker host and make it available to root and systemd for all GitHub installs and updates. Only a source build without the timer can run without Cosign. Docker pulls the image, then Cosign checks its immutable SHA-256 reference against the exact repository workflow, version tag and GitHub Actions OIDC issuer. Compose receives the verified digest. A missing signature, wrong identity, ambiguous digest or verification failure stops deployment. No unsigned fallback is attempted. If the first deployment fails after the configuration directory is created, fix the cause and use --update.

Protect main, release tags and the CI workflow. Limit who can create tags. A signature attests to the workflow identity and does not guarantee safe code.

Admin browsers check the public GitHub latest-release API hourly with credentials and referrer omitted. GitHub receives the browser IP. Settings shows the installed build and available release or a lookup error. The sidebar highlights newer stable versions for tagged builds. A local dev build has no comparable release number.

Publish a vX.Y.Z tag, wait for the matching X.Y.Z multi-architecture GHCR image and successful signing job, then publish the stable GitHub Release. Ensure the image is accessible to the host. The update service only accepts numeric stable versions and skips equal or older tags. Older releases without the expected signature are not eligible.

## One-click update

Settings shows an **Update to X.Y.Z** button to administrators when a newer stable release exists and an update worker is connected. The installer uses a systemd unit. The repository’s Docker Compose configuration starts a separate worker automatically.

1. The panel checks GitHub server-side and accepts only the current latest stable release that is newer than the installed one. It writes `request.json` (version, user, time; mode 0600) to `/srv/craftd/update/` and records it in the audit log. Only one request can be open. A request the host ignores for 15 minutes expires.
2. The update worker validates the request, checks the signature and snapshots the panel database and TOTP key. It deploys the new panel and checks its health. If deployment fails, the worker restores the snapshot and previous image.
3. The host writes `status.json` (phase, version, result, timestamps, error) that Settings polls. The panel is down for a moment while it restarts. Settings reconnects and shows the result. Reload the page after a successful update to load the new interface.

`install.py` installs and enables the path unit on every fresh install and on every `--update` of an existing installation, and writes `host.json` next to the request. To turn the feature off run `sudo systemctl disable --now craftd-update-request.path` and delete `/srv/craftd/update/host.json`. Run `--update` again to re-enable it.

For a Compose checkout, run `docker compose up -d --build` once to deploy the new panel and the `craftd-updater` service. Keep the two services in this Compose project and the panel service on the default image name. The worker uses the Docker socket to replace the panel service and its health check runs over the Compose network. It verifies the release digest before assigning the local image tag. Worker logs are available with `docker compose logs craftd-updater`. The update does not restart Minecraft containers. For a manually managed container or a different Compose layout, dashboard updates require a compatible worker that implements the same request and status files.

For installer-managed deployments run these commands on the host.

```sh
sudo python3 /opt/craftd/install.py --update
sudo python3 /opt/craftd/install.py --update --auto
systemctl list-timers craftd-update.timer
journalctl -u craftd-update.service
sudo systemctl disable --now craftd-update.timer
```

The second command also installs the timer. It runs between 04:00 and 04:15 host time with catch-up after downtime. The panel may restart during active work. Schedule a maintenance window and back up /srv/craftd, including craftd.db and totp.key, before enabling it. The installer-managed update stops the panel and saves craftd.db, its WAL if present, totp.key and the image configuration in a private snapshot under /opt/craftd before upgrading. Failed startup or a failed loopback health check triggers automatic restoration. The backup covers panel state only. It does not snapshot running worlds or a custom data directory. Keep /srv/craftd and the local health endpoint intact for this workflow.

To roll back manually, first disable the update timer if enabled and run `sudo python3 /opt/craftd/install.py --rollback`. This replaces panel data with the last pre-update state, including account and permission changes. Sessions are cleared. Ensure the old image is available, review account changes after recovery, and keep separate world backups. Review old snapshot directories manually as they contain secrets and consume disk space. If deployment fails inspect Compose logs, restore a consistent data snapshot if necessary and set CRAFTD_TAG and CRAFTD_IMAGE in /opt/craftd/.env to the matching version and its previously verified image digest before running docker compose up -d there.

## Modrinth

See [mod updates](mods.md). These are independent from panel releases.
