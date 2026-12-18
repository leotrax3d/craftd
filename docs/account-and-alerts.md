# Account security and operational alerts

## Passkeys

Set CRAFTD_PUBLIC_URL to your canonical browser origin, such as https://panel.example.org, and keep it stable. Use HTTPS with a DNS name or http://localhost:8080 for local testing. IP literals are unsupported. Use a recent browser with WebAuthn JSON support.

Under Account, enter the current password and select Add passkey. Approve the browser prompt with a device PIN, biometrics or compatible security key. Up to ten credentials can be associated with an account. Thereafter enter the username on the login screen and choose Sign in with passkey. TOTP remains a separate required step for accounts with TOTP enabled. Password login remains available.

Only public credentials are stored. A registration or authentication challenge expires after three minutes and can be consumed once. Remove a lost credential in Account and revoke the corresponding sessions. A password reset invalidates existing passkeys and sessions. The username-based sign-in flow can reveal whether an account has enrolled a passkey. Keep the panel behind trusted access controls.

## Sessions

The account page lists the current user's sessions by number, last activity and expiration. Activity updates at most once per minute in normal use. Sessions dating from before the migration appear when next used. Revocation removes the persisted session. Subsequent requests require authentication. An open console checks its login again before sending a command and at its periodic permission check. Signing out the current session returns to login.

## Operational alerts

Administrators see a banner in the panel for crashes, automatic crash restarts and failed backups. The panel checks every minute while active. It shows up to twenty events from the preceding 24 hours. Marking events read is local to this browser and administrator. The events remain in the audit log. No external notification service is contacted.

The same banner shows a persistent warning when the data filesystem reaches 90% usage, including available space in GiB. Separate backup volumes and the Docker image store may use different filesystems. Monitor those separately. Acknowledge events after reviewing the audit log and server console.
