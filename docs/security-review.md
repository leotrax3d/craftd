# Release security review

Scope covers the HTTP router, permission boundaries, selected data paths, the Docker guard and update workflow. Evidence comes from a code review and local tests with disposable databases, fake Docker and fake Modrinth. This is not a penetration test or a third-party audit.

## Findings and changes

| Priority | Risk | Disposition |
| --- | --- | --- |
| High impact, deployment | Panel control includes the host Docker socket. First setup must be private. | The installer publishes only on loopback and sets a matching origin. Keep the host trusted. Standard Compose deployments still require operator network controls. |
| High impact | A version tag alone does not authenticate a panel image with access to the Docker socket. | The release workflow signs the image index. The installer verifies the image digest, issuer and tag-specific workflow identity before Compose starts the new image. Rejection was tested with mock signatures. Verify the full chain on the first signed GitHub release. |
| Medium | An automatic mod write could overlap a panel start, deletion, manual mod operation or backup job registration. | Serialize those operations per server and skip automatic writes during active backup or restore jobs. External Docker operations and direct file edits remain outside this lock. |
| Medium | A user may lose rights after enabling unattended updates. | Resolve the actor again and require Settings on every run and update. User or server deletion cascades to the preference. |
| Medium, residual | Stable third-party releases can still contain harmful or breaking changes. | Opt-in only. Check version, project, loader, publication time, required projects and SHA-512. Use snapshots. No automatic rollback or guarantee of dependency version compatibility. |
| Low, privacy | Release checks disclose the administrator's network address to GitHub. | Requests omit cookies and referrers. An unavailable API leaves local administration usable. |

## Coverage

The regression test in backend/src/api/tests.rs exercises all 76 protected method/path pairs without a session. The router applies the origin layer outside authentication. Public routes are health, setup status and initial creation, password login, passkey login start and finish, and second-factor login. Tests cover concurrent setup, repeated login failures, rate limits, origin mismatches, session invalidation and TOTP.

| Area | Expected boundary |
| --- | --- |
| Minecraft version catalog | Authenticated session |
| Alerts | Administrator, recent audit events and data filesystem capacity |
| Sessions and passkeys | Current user only, password for registration, expiring single-use challenges |
| Mod rollback | Settings, stopped server, verified saved JAR |
| Account | Current session and account-specific verification for sensitive changes |
| Users, grants, audit, server creation, modpack catalog | Administrator |
| Listing, status, statistics and installed mods | Visible servers only |
| Start, stop, restart and kill | Control and matching managed container labels |
| Server deletion | Settings plus administrator or owner, with confirmation |
| Console | Origin and visibility for streams, Console for commands |
| Files, downloads, uploads and unzip | Files, relative paths and descriptor-based no-follow operations, bounded uploads and archive expansion |
| Players | Players permission and validated list, player and address inputs |
| Backups | Backups on the specific server, filtered global list and administrator storage settings |
| Schedules | Visibility plus kind-specific rights for changes, Settings for crash policy |
| Properties and mod changes | Settings, validated input and protected managed properties |

The file manager intentionally permits JAR uploads. Treat Files as a code deployment privilege. The Modrinth path additionally restricts filenames and CDN URLs and verifies temporary downloads before rename. Docker operations on existing servers use the managed label and matching server UUID. Review host configuration, backups, update provenance and logs before rollout. The tests do not establish exhaustive coverage of every filesystem race, external dependency or proxy configuration.
