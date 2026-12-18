# prompts.md – craftd

Prompt-Reihenfolge zum Vibecoden mit Claude Code. Jeden Prompt in einer **neuen Session** starten, erst weitermachen, wenn der vorherige Schritt läuft und committet ist. Claude liest automatisch die `CLAUDE.md`.

Tipp: Bei größeren Schritten zuerst mit **Plan Mode** (Shift+Tab) einen Plan erstellen lassen, prüfen, dann umsetzen.

---

## Phase 0 – Grundgerüst

### 0.1 Repo-Setup
```
Lies CLAUDE.md. Lege die komplette Projektstruktur an:
- Rust-Crate in /backend mit axum, tokio, sqlx (SQLite), tracing, rust-embed
- React + Vite + TypeScript in /frontend mit Tailwind und shadcn/ui
- Backend liefert das gebaute Frontend über rust-embed aus, /api/v1/health gibt {"status":"ok"} zurück
- Vite-Dev-Server proxied /api auf :8080
- AGPL-3.0 LICENSE, .gitignore, .editorconfig
Noch keine Features. Am Ende müssen cargo run und npm run dev funktionieren.
```

### 0.2 Docker & CI
```
Erstelle ein Multi-Stage-Dockerfile (Frontend-Build → Rust-Build → schlankes Runtime-Image)
und eine docker-compose.yml, die den Docker-Socket und ein /data-Volume einbindet.
Füge GitHub Actions hinzu: fmt, clippy, test, frontend lint/typecheck/build,
und bei Tags ein Multi-Arch-Image (amd64 + arm64) nach GHCR pushen.
Ziel: finales Image so klein wie möglich, nenne mir die Größe.
```

### 0.3 i18n & Layout
```
Richte react-i18next mit en.json und de.json ein und baue das App-Layout:
Sidebar (Server, Backups, Benutzer, Einstellungen), Topbar mit Sprachwahl und User-Menü,
Dark Mode als Standard, mobil nutzbar. Nur leere Seiten als Platzhalter.
```

---

## Phase 1 – Auth & Sicherheit

### 1.1 Setup-Wizard & Login
```
Implementiere Auth laut CLAUDE.md:
- DB-Migration für users und sessions
- Beim ersten Start (keine User in der DB) zeigt das Frontend einen Setup-Wizard für den ersten Admin
- Login/Logout mit argon2 und Session-Cookies (HttpOnly, Secure, SameSite=Strict), CSRF-Schutz
- Rate-Limit + Sperre nach Fehlversuchen
- Auth-Middleware für alle /api/v1-Routen außer health, setup und login
Schreibe Tests für Login, falsches Passwort, Rate-Limit und Zugriff ohne Session.
```

### 1.2 Rollen & Rechte
```
Füge Rollen (Admin, Moderator, Viewer) und Rechte pro Server hinzu.
Admins verwalten Benutzer im UI (anlegen, Rolle ändern, löschen, Passwort zurücksetzen).
Baue einen Permission-Check-Helper, der in jedem Server-Endpoint benutzt werden muss.
Lege ein Audit-Log an (wer hat wann was gemacht) mit Ansicht für Admins.
```

### 1.3 2FA
```
Optionale TOTP-2FA pro Benutzer: Einrichtung per QR-Code, Backup-Codes, Abfrage beim Login.
```

---

## Phase 2 – Kern

### 2.1 Docker-Anbindung
```
Baue das docker-Modul mit bollard:
- Server anlegen = Container aus itzg/minecraft-server mit Labels craftd.managed=true und craftd.server_id
- Bind-Mount CRAFTD_DATA_DIR/servers/<uuid>, zufälliges RCON-Passwort, RAM-Limit, Port-Mapping
- Autopause standardmäßig an
- Start, Stop, Restart, Kill, Löschen (mit Bestätigung, Daten optional behalten)
- Alle Operationen dürfen nur Container mit craftd.managed-Label anfassen
Speichere Server-Metadaten in SQLite. Prüfe Eingaben (Name, Port-Bereich, RAM, Typ, Version).
```

### 2.2 Serverliste & Anlegen-Dialog
```
Baue im Frontend:
- Serverliste als Karten: Name, Typ/Version, Status (läuft/schläft/gestoppt), Spieler, CPU/RAM live
- Dialog "Server anlegen": Typ (Vanilla, Paper, Fabric, Forge, NeoForge), Version aus Mojang-Manifest, RAM, Port, EULA-Checkbox
- Start/Stop/Restart-Buttons mit Ladezustand
Statusdaten per Polling oder WebSocket, ressourcenschonend.
```

### 2.3 Live-Konsole
```
Live-Konsole pro Server:
- WebSocket /api/v1/ws/servers/:id/console streamt Container-Logs
- Befehle werden per RCON gesendet (eigenes rcon-Modul)
- Frontend mit xterm.js, Befehlsverlauf mit Pfeiltasten, Auto-Scroll
- Nur Benutzer mit Konsolen-Recht dürfen Befehle senden, Viewer nur lesen
```

---

## Phase 3 – Verwaltung

### 3.1 Spieler
```
Seite "Spieler" pro Server: Online-Spieler, Whitelist, OPs, Bans.
Hinzufügen/Entfernen per RCON, wenn der Server läuft, sonst direkt in den JSON-Dateien.
Spielerköpfe als Avatare anzeigen.
```

### 3.2 server.properties
```
Editor für server.properties: bekannte Felder als Formular (mit Beschreibung, i18n),
unbekannte Felder als Key/Value. Hinweis, dass ein Neustart nötig ist.
```

### 3.3 Datei-Manager
```
Datei-Manager pro Server: Ordner durchsuchen, Textdateien bearbeiten (Code-Editor mit Syntax-Highlighting),
Upload (Drag & Drop, Größenlimit), Download, Umbenennen, Löschen, Zip entpacken.
WICHTIG: Pfade kanonisieren, alles außerhalb des Server-Ordners ablehnen, Symlinks nach außen blockieren.
Schreibe Tests mit Path-Traversal-Versuchen (../, absolute Pfade, Symlinks, URL-Encoding).
```

---

## Phase 4 – Backups

```
Backups laut CLAUDE.md:
- Manuelles Backup als tar.zst (vorher save-off/save-all per RCON, danach save-on)
- Zeitplan pro Server (Cron-ähnlich, im UI einfach wählbar), Aufbewahrung (z. B. letzte N)
- Wiederherstellen mit Bestätigung, Server wird dafür gestoppt
- Backup-Zielordner einstellbar, Fortschritt im UI
```

---

## Phase 4b – Geplante Aufgaben

```
Baue das scheduler-Modul laut CLAUDE.md:
- Zeitpläne pro Server für Neustart, Backup und beliebige RCON-Befehle (im UI einfach wählbar: täglich/wöchentlich/Intervall, Experten-Modus mit Cron)
- Vor einem geplanten Neustart Ankündigungen im Chat (10 min, 1 min, 10 s), Texte im UI anpassbar
- Auto-Restart bei Absturz mit Limit (z. B. max. 3 Versuche in 10 min), danach Status "abgestürzt"
- Zeitpläne in SQLite speichern, überleben einen Neustart von craftd
- Verlauf der letzten Ausführungen mit Erfolg/Fehler im UI
Schreibe Tests für die Zeitplan-Berechnung und das Crash-Limit.
```

---

## Phase 5 – Modrinth

```
Modrinth-Integration:
- Suche nach Mods/Plugins/Modpacks, automatisch gefiltert nach Loader und Version des Servers
- Installieren, Aktualisieren, Entfernen; installierte Projekte in der DB merken
- Modpacks beim Anlegen eines Servers auswählbar (itzg MODRINTH_PROJECT nutzen)
- Nutze die öffentliche Modrinth-API mit eigenem User-Agent, Ergebnisse cachen
```

---

## Phase 6 – Release

### 6.1 Security-Review
```
Mach ein komplettes Security-Review des Projekts anhand der Security-Regeln in CLAUDE.md.
Prüfe jeden Endpoint auf Auth und Permission-Check, alle Datei-Operationen, Docker-Aufrufe und Eingabevalidierung.
Liste alle Funde nach Schwere sortiert und behebe sie.
```

### 6.2 Doku & README
```
Schreibe ein README (Features, Screenshots-Platzhalter, Installation mit docker compose,
Reverse-Proxy-Beispiele für Caddy, Traefik und Nginx, Vergleich mit Crafty Controller)
und eine Doku in /docs. Dazu CONTRIBUTING.md, SECURITY.md und Issue-Templates.
```

### 6.3 Performance-Check
```
Miss RAM-Verbrauch im Leerlauf, Image-Größe und Binary-Größe. Ziel: < 50 MB RAM im Leerlauf.
Finde die größten Verbraucher (cargo bloat, Bundle-Analyse) und optimiere.
```

---

## Nützliche Allzweck-Prompts

**Bug fixen**
```
Fehler: <Beschreibung + Log>. Finde zuerst die Ursache, erkläre sie mir kurz, dann fixen und einen Test schreiben, der den Bug abdeckt.
```

**Review vor dem Commit**
```
Prüfe meine aktuellen Änderungen gegen die Checkliste "Before finishing a task" in CLAUDE.md.
```

**Feature planen**
```
Ich will <Feature>. Mach zuerst einen Plan (betroffene Dateien, API, DB-Änderungen, Sicherheitsfragen), noch nichts umsetzen.
```
