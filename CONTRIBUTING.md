# Contributing to craftd

Start from main and use a topic branch. Keep each change focused. Use Conventional Commits and describe the user impact, tests and migration implications in your pull request. Include screenshots for visual changes. Report sensitive findings through [SECURITY.md](SECURITY.md).

## Local checks

Use stable Rust with rustfmt and clippy, Node 22 or later, Python 3.9+ and Docker Compose v2.

```sh
(cd frontend && npm ci && npm run lint && npm test && npm run build)
(cd backend && export SQLX_OFFLINE=true && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --locked)
python3 -B -m unittest test_install
git status --short
```

Rust tests regenerate TypeScript bindings under frontend/src/api/types. Commit intentional changes alongside the Rust definitions. Add migrations for schema changes and refresh SQLx offline metadata when changing checked queries. Keep English and German locale keys in sync. Use fake Docker and Modrinth fixtures in tests. Never use a production data directory for development.

For server actions, test both a permitted request and a denied request. Verify the origin and session layers remain active. Use server-scoped permissions, managed containers and the existing file helpers. Avoid secrets in logs, screenshots and fixtures.
