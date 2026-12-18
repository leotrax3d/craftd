# Reporting security issues

Use [GitHub private vulnerability reporting](https://github.com/leotrax3d/craftd/security/advisories/new) if available. Otherwise contact the repository owner privately through a verified contact on their GitHub profile. Keep technical details out of public issues.

Include the affected release or commit, operating system, deployment mode, required permissions, expected access boundary, observed result and a minimal reproduction using disposable data. Remove cookies, tokens, private keys, IP addresses and player information. Do not test against installations you do not own.

## Operator checklist

- Complete setup locally before exposing the login page. Use HTTPS with an explicit public URL. Trust only your actual proxy addresses.
- Docker socket access grants control of the host. Restrict panel and systemd configuration to trusted operators. Treat permission to change files or install mods as permission to run code in the game container.
- Keep an offline copy of the database, TOTP key and worlds. Test restores before enabling unattended updates. Rotate exposed credentials and invalidate affected sessions.
- Protect release tags and CI workflow changes. Installer-managed GitHub updates require Cosign verification. A plain Docker Compose pull of latest does not run that verifier. Prefer stable images. Review release notes before migrations. A Modrinth hash verifies a download against its metadata and cannot establish the safety of third-party code.
