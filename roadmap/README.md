# Roadmap

Splittys Roadmap in empfohlener Reihenfolge. Leitprinzip: **Features vor Rewrites** — User-sichtbaren Value liefern bevor Infrastruktur umgebaut wird.

## Roadmap und OpenSpec

Seit Oktober 2026 läuft die Umsetzung über [OpenSpec](../openspec/). Die Rollen:

| Ort | Was dort steht |
|---|---|
| `roadmap/README.md` | Dieser Index: Reihenfolge, Leitprinzipien, Abhängigkeiten. |
| `roadmap/NN-*.md` | Historie der abgeschlossenen Milestones (1–5a) und noch nicht ausgearbeitete Ideen (102). |
| `openspec/changes/` | Ausgearbeitete Vorhaben. **Drafts** haben nur Proposal (und ggf. Design), Delta-Specs und Tasks kommen, wenn der Change dran ist. Laufende Changes haben alle Artefakte. |
| `openspec/specs/` | Was das System heute garantiert (Verhalten, Protokolle, Security-Invarianten). Aus dem Code abgeleitet. |
| `docs/architecture.md` | Wie es intern gebaut ist. Bewusst nicht als Spec. |

Ablauf:
- **Neue Idee** → direkt als Draft-Change (`/opsx:explore` zum Durchdenken, dann einen Change mit Draft-Kopf anlegen) und hier in die Tabelle eintragen. Kein neues Roadmap-Doc mehr.
- **Draft wird angegangen** → Proposal gegen die Specs prüfen, Delta-Specs, Design und Tasks ergänzen, umsetzen (`/opsx:apply`), archivieren (`/opsx:archive`). Danach verlinkt die Tabelle die betroffenen Specs.
- Bugs, veraltete Doku und Testlücken aus dem Aufbau der Baseline: [`docs/issues/openspec-baseline-findings.md`](../docs/issues/openspec-baseline-findings.md).

## Milestone 7, Remote Development (abgeschlossen)

Ziel: auf einer VM oder in einem DevPod-Workspace entwickeln, als wäre es lokal. Splitty läuft dort persistent weiter (Claude-Code-Sessions, Panes, Screens), der eigene Rechner zeigt nur an. Unter Windows auch ganz ohne WSL, wenn man nur remote arbeitet.

| Schritt | Change | Was es bringt | Status |
|---|---|---|---|
| 7.0 | `architecture-model` | Architekturmodell plus Import-Test, damit die neuen Bausteine (Crate `splitty-remote`, Bridge auf dem Host) vorher im Modell stehen. Modell in [`architecture/`](../architecture/README.md), geprüft von `cargo test` | ✅ Done |
| 7.1a | `remote-connect` | `splitty connect` alltagstauglich: Tunnel baut sich selbst neu auf, Bind auf `127.0.0.1`, `--no-open`, Exit-Status, fragt den Host nach dem Daemon, Hostname im Fenster. Specs: `cli`, `access-control` | ✅ Done |
| 7.1b | `remote-install` | Auto-Install des passenden Servers auf dem Host über SSH, Crate `splitty-remote` (auch nativ unter Windows), Versionen nebeneinander. Specs: `remote-hosts`, `cli`, `access-control` | ✅ Done |
| 7.1c | `remote-handshake` | Handshake in einem SSH-Aufruf, Daemon-Start auf freiem Port (auch nach Reboot), Neuinstallation nach Container-Rebuild, Bridge ohne Credential für 7.3, Protokollversion. Specs: `remote-hosts`, `cli`, `server-modes`, `access-control` | ✅ Done |
| 7.1d | `remote-aarch64` | Statischer aarch64-Server im Release, eingebaut in den statischen x86_64-Server (der damit auf beiden Architekturen installiert), CI baut aarch64 mit. Spec: `remote-hosts` | ✅ Done |
| 7.2a | `remote-supervisor` | Tunnel-Supervisor in `splitty-remote` (für die Desktop-Apps), `ssh.exe` unter Windows, bekannte Hosts (zuletzt verbunden plus `~/.ssh/config`), `connect --json` für die Electron-Shell. Specs: `cli`, `remote-hosts` | ✅ Done |
| 7.2b | `remote-window` | Remote in der Desktop-App: ein Fenster pro Host, ohne lokalen Server, unter Windows ohne WSL (`ssh.exe`). Rechtloses Fenster mit eigenem Cookie-Speicher, Host-Auswahl mit Fortschritt (Command-Palette, Mod+Shift+P), Payloads für beide Architekturen in allen Apps. Specs: `desktop-remote`, `access-control`, `server-modes`, `remote-hosts` | ✅ Done |
| 7.2c | `remote-ports` | Ports von Dev-Servern auf dem Host lokal erreichbar: `connect --forward 3000,5173`, gleicher lokaler Port wenn frei, als `localhost` angekündigt (kein Splitty-Cookie für den Dev-Server), beim Reconnect mit aufgebaut. Specs: `cli`, `access-control` | ✅ Done |
| 7.3a | `connection-scoped-frontend` | Frontend hält mehrere Server-Verbindungen (je eigener Mux-, Session- und Attach-Client), Screens an ihre Verbindung gebunden, Nachrichten nur gegen die eigene Verbindung aufgelöst; Härtung: zufällige IDs, inaktive Screens `inert`, Server-Commands nur auf eigene Screens. Specs: `workspace-model`, `mux-protocol` | ✅ Done |
| 7.3b | `remote-screens` | Remote-Screens neben lokalen Screens im selben Fenster, der lokale Server als Transport-Hub (`/ws/remote`: Install, Handshake, Bridge, Relay ohne Umschreiben). Host-Auswahl, Fortschritt im Screen, Wiederöffnen laufender Screens, Badges, Reconnect pro Host, Zuklappen statt Beenden. Specs: `remote-screens`, `access-control` | ✅ Done |
| 7.3c | `remote-screens-persistence` | Remote-Screens überleben den Neustart (Liste beim lokalen Server, Verbinden erst beim Anzeigen), „Auf Hosts“, Update inkompatibler Hosts mit Warnung. Specs: `remote-screens`, `access-control` | ✅ Done |
| 7.4 | `remote-ports-auto` | Automatisch erkannte Ports (lauschende Prozesse der Sessions auf dem Host, `ports.changed`) mit Liste, Hinweis und klickbaren `localhost`-Links in Remote-Panes, wie VS Code; Forwards über den Hub (`/api/remote/forwards`), automatisches Forwarding per Einstellung (aus). Specs: `remote-screens`, `mux-protocol`, `access-control` | ✅ Done |
| 7.5 | `persistent-host-directory` | Host-Gruppen statt Badge pro Screen; zuletzt gesehene Screens bleiben nach Detach erhalten, Aufklappen verbindet ohne neuen Screen. | ✅ Done |

Milestone 7 ist fertig (Oktober 2026):
- **Browser:** am 2026-11-15 mit `remove-browser-access` entfernt. Host-Verbindungen laufen über den Hub der nativen App; Terminalzugriff bleibt mit `ssh -t me@192.0.2.10 splitty attach` möglich.
- **Desktop-Apps:** Sie öffnen einen Host als eigenes, rechteloses Fenster, unter Windows auch ganz ohne WSL. (Diese Remote-Fenster gingen am 2026-11-15 mit der Tauri-Shell in `remove-tauri-shell`; die native App zeigt die Screens eines Hosts im eigenen Fenster.)
- **Lokale Fenster:** Sie zeigen Remote-Screens neben lokalen Screens, über den lokalen Server als Hub. Die Remote-Screens überleben den Neustart, Zuklappen beendet nichts, und Ports der Sessions auf dem Host sind einen Klick entfernt.

Offen aus dem Milestone:
- die vorläufigen Entscheidungen in [`openspec/open-decisions.md`](../openspec/open-decisions.md);
- die Prüfung der Desktop-Apps unter Windows und macOS (bisher nur typgeprüft bzw. per CI-Build, CI läuft erst nach einem Push);
- der WSL-Installer auf `splitty-remote` (110).

## Milestone 8, Sessions unabhängig vom Server (abgeschlossen)

Ziel: Prozesse in Splitty überstehen Updates, Neustarts und Abstürze des Daemons, und man erreicht sie auch ohne Splitty-Fenster, etwa aus einem SSH-Terminal. Danach übernimmt Splitty sie wieder, ohne dass ein Prozess davon etwas merkt.

| Schritt | Change | Was es bringt | Status |
|---|---|---|---|
| 8.1 | `terminal-attach` | `splitty attach`: eine Session des Daemons im Terminal, z. B. per SSH, gleichzeitig mit dem Fenster; Auswahl aus einer Liste, Detach mit Ctrl+\, Größe wie ein Pane. Der Daemon bleibt Besitzer, „zurück zu Splitty“ heißt Detach. Spec: `cli` | ✅ Done |
| 8.2 | `session-keepers` | Ein Keeper-Prozess pro Session im Daemon-Modus hält PTY und Prozess. Neustart, Update und Absturz des Daemons beenden keine Session mehr, Scrollback und Exit-Codes bleiben; `daemon stop` lässt Sessions laufen (`--end-sessions` beendet sie), `daemon restart` als Update-Befehl; `splitty attach` auch ohne Daemon, der startende Daemon übernimmt wieder. Specs: `session-keepers`, `server-modes`, `terminal-sessions`, `cli`, `access-control`, `control-api` | ✅ Done |
| 8.3 | `keeper-host-updates` | Die Clients erfahren davon: Handshake, `remote.ready` und der `incompatible`-Fehler melden `keepsSessions`, die Update-Warnung nennt endende Panes nur noch bei Daemons ohne Keeper, `connect` aktualisiert einen älteren Daemon mit Keepern selbst (nie einen neueren), die Desktop-App startet nach einem Absturz den Daemon der wartenden Keeper statt eines leeren eingebetteten Servers. Specs: `remote-hosts`, `remote-screens`, `cli`, `server-modes` | ✅ Done |

## Als Nächstes

`remove-tauri-shell` hat am 2026-11-15 die Tauri-Shell um den Web-Client entfernt (Crate `crates/splitty-tauri`, ihre Remote-Fenster, CI-Jobs, Make-Targets und Pakete); die native App ist die einzige Desktop-App. Windows ohne WSL hat damit bis [`native-windows-without-wsl`](../openspec/changes/native-windows-without-wsl/proposal.md) (123) keine Desktop-App, auch nicht aus dem Quellcode. Der Web-Client im Browser, das Browser-Gateway und `splitty serve` sind ebenfalls entfernt (`remove-browser-access`, 2026-11-15).

`remove-web-only-surface` hat die nur vom Web-Client genutzten Teile des Protokolls, der Einstellungen und der Themes entfernt.

Der Nachtrag `remote-forwards-persistence` (manuelle und gespeicherte Dev-Port-Weiterleitungen mit Labels, dauerhaftem Stop/Resume und Wiederherstellung beim Verbinden des Hosts) ist seit 2026-10-28 archiviert. SSH-Lab und Browser-Abnahme liefen dafür in einem Linux-Container, da der Lab nicht in CI läuft; die übrigen kleineren Testlücken stehen in `docs/issues/openspec-baseline-findings.md`.

Aus einem Praxistest auf einem VPS folgten drei Nachträge, alle am 2026-10-14 archiviert: `remote-development-ux` räumt die Bedienung von Hosts und Ports auf; `remote-open-vscode` ergänzt „Open in VS Code“ für den aktuellen Ordner eines Remote-Terminals; `terminal-folder-actions` ergänzt „Copy SSH Path“ und „Open in VS Code“ für lokale Terminals im Browser. Live-Prüfungen auf Windows/macOS und mit installiertem Editor stehen aus.

[Milestone 8](#milestone-8-sessions-unabhängig-vom-server-abgeschlossen) ist abgeschlossen: `terminal-attach`, `session-keepers` und `keeper-host-updates` sind seit 2026-10-28 archiviert, ebenso der Quick Win `session-scratchpad` (108): ein Scratchpad pro Terminal-Session unter dem Pane (`Cmd/Alt+J`), mit der Session gespeichert und für Agents in Panes unsichtbar. Vor **112** vorgezogen und seit 2026-11-06 archiviert: **105** (`splitty open` mit Viewer-Panes) und **111** (Annotationen, Review an ein Terminal, Threads mit Antworten von Agents und `splitty review`). Ihre Folge-Drafts sind 115 bis 119. Die vier Server-Schritte aus **112** sind seit 2026-11-06 abgeschlossen: Templates, Pane-Zustand, Einstellungen und Host-Entscheidungen liegen beim Server. Die anschließende Mux-Korrektur (`mux-layout-consistency`, 2026-11-07) validiert Split-Größen gegen die tatsächliche Kinderzahl und vereinheitlicht Änderungs- und Fehlermeldungen für geteilte Layouts; die fensterlokale Tab-Auswahl bleibt unabhängig. Der Linux-Spike aus **120**, [Native UI mit GPUI](../openspec/changes/native-ui-gpui/proposal.md), ist zum nativen Workspace ausgebaut: Ghostty-Terminals, lokale Screens, Splits, Tabs samt Drag-and-drop und Transfer, ein Screen-Drawer sowie Remote-Screens mit explizitem Verbinden, Wiederöffnen und Reconnect sind umgesetzt. Ein nativer Settings-Editor ändert Darstellung, Terminalfarben und Workspace-Einstellungen über den lokalen Server, auch wenn ein Remote-Screen ausgewählt ist. [Befunde und offene Prüfungen](../docs/gpui-spike.md) dokumentieren echte Linux-Fenstertests für Bedienung, Session-Erhalt und lokale Settings; die Remote-Basis einschließlich Recovery ist dort ebenfalls geprüft. Eine separate native Windows-Vorschau besteht den integrierten Workspace-Test mit echten WSL-Terminals, Splits, Tabs und Screens auf Hardware-Rendering sowie einen Start-/Schließtest. Mausbedienung, Settings und Remote-Screens unter Windows sowie macOS bleiben eigene Plattformprüfungen. Die native Host-Verwaltung unterstützt jetzt direkte SSH-Ziele, Anzeigenamen auch im Drawer und Entfernen ohne Verlust laufender Remote-Terminals; der vollständige Ablauf ist unter Linux geprüft. Auch die ausgehende Port-Bedienung ist unter Linux geprüft: erkannte und manuelle Ports, Labels, Speichern, Pausieren/Fortsetzen, alternative lokale Ports und Links aus dem ursprünglichen Remote-Terminal. Als Nächstes folgen die Animationen und Detailbedienung des Drawers, Screen-Reihenfolge per Drag-and-drop sowie der native Update-Ablauf für Hosts. Weitere Host-Aktionen, breitere Remote-Fehlerfälle und Latenzmessungen auf echter GPU bleiben offen. Mit `native-default-desktop` ist der native Client die Desktop-App, die CI baut und Releases veröffentlichen: NSIS-Installer für Windows (startet ohne Argumente und installiert sein WSL-Backend), dmg für macOS (Apple Silicon) sowie deb, rpm und tar.gz für Linux x86_64. Die Electron-Shell ist entfernt (`remove-electron-shell`), die Tauri-Shell ebenso (`remove-tauri-shell`, 2026-11-15). Der Web-Client im Browser und sein Gateway sind mit `remove-browser-access` entfernt (2026-11-15). Offen sind die ersten CI- und Release-Läufe der neuen Pakete, ein natives Paket für Intel-Macs und ein natives AppImage. Wiederverwendbare Client-Logik aus 112 wird anhand konkreter Funktionen geprüft, ohne vorab einen gemeinsamen WASM-Kern festzulegen. Danach kommt [Milestone 6, Terminal Intelligence](../openspec/changes/terminal-intelligence/proposal.md) in Frage.

## Empfohlene Reihenfolge

| # | Milestone | Status | Voraussetzung |
|---|-----------|--------|---------------|
| 1 | [Multiplexer Backend](01-multiplexer-backend.md) | ✅ Done | — |
| 2 | [Notification System](02-notifications.md) | ✅ Done | Milestone 1 |
| 3 | [Svelte-Migration](03-svelte-migration.md) | ✅ Done | Milestone 1 |
| 3a | [Theming System](03a-theming-system.md) | ✅ Done | Milestone 3 |
| 4 | [Rust Backend](04-rust-backend.md) | ✅ Done | Milestone 1 |
| 5 | [Persistent Daemon](05-persistent-daemon.md) | ✅ Done | Milestone 1 + 4 |
| 5a | [Remote Connect](05a-remote-connect.md) | ✅ Done (Ausbau: Milestone 7) | Milestone 5 |
| 6 | [Terminal Intelligence](../openspec/changes/terminal-intelligence/proposal.md) | Draft (Ebene 1 teils umgesetzt) | Milestone 2 + 4 |
| 7 | Remote Development: Schritte 7.0–7.4 siehe [oben](#milestone-7-remote-development-abgeschlossen) | ✅ Done | Milestone 5 + 5a |
| 8 | Sessions unabhängig vom Server: Schritte 8.1–8.3 siehe [oben](#milestone-8-sessions-unabhängig-vom-server-abgeschlossen) | ✅ Done | Milestone 5 |

```
Milestone 1: Multiplexer Backend  ✅
    │
    ├──→ Milestone 2: Notification System  ✅
    │         └──→ Milestone 6: Terminal Intelligence
    │
    ├──→ Milestone 3: Svelte-Migration  ✅
    │         └──→ Milestone 3a: Theming System  ✅
    │
    └──→ Milestone 4: Rust Backend  ✅
              └──→ Milestone 5: Persistent Daemon  ✅
                        ├──→ Milestone 5a: Remote Connect  ✅
                        │         └──→ Milestone 7: Remote Development  ✅
                        └──→ Milestone 8: Sessions unabhängig vom Server  ✅
```

Die abgeschlossenen Schritte und ihre Beschreibungen bleiben als historische Planung erhalten;
Browser-Pfade daraus sind seit 2026-11-15 (`remove-browser-access`) nicht mehr verfügbar.

## Milestone-Beschreibungen

**Milestone 1** macht den Server zur Source of Truth für Layout und Sessions. Shadow Mode: Client ist autonom, Server spiegelt. Fire-and-forget Ops, client-generierte IDs.

**Milestone 2** bringt ein vollständiges Notification-System: Process-Lifecycle-Events (Exit, Crash), generische Title-Icon-Animation-Detection, Drawer-Badges, Toast-Popups und Desktop-Notifications.

**Milestone 3** migriert das Frontend von React nach Svelte 5. Löst die architektonischen Probleme die mit React entstanden sind (Memory Leaks, HMR-State-Leaks, Hook-Drift).

**Milestone 3a** baut ein dockview-agnostisches Theming-System: Splitty-eigene CSS-Tokens (`--splitty-*`), Ghostty-kompatible Themes, palette-basierte Token-Derivation.

**Milestone 4** portiert das Go-Backend nach Rust. Gleiche Types, gleicher Reducer, gleiches Protokoll. `portable-pty` für Cross-Platform-PTY, `vte` für die Parser-Pipeline in M6.

**Milestone 5** macht den Server zum eigenständigen Hintergrund-Daemon mit State-Persistenz. Persistenz ist eine Server-Eigenschaft (Daemon vs. Embedded), nicht per-Screen. `mux.welcome` enthält `serverMode`. Sessions werden beim Neustart aus persistiertem State respawnt.

**Milestone 5a** ermöglicht Remote-Verbindungen über SSH-Tunnel (`splitty connect user@host`). Die Architektur war schon immer netzwerk-transparent — dieser Milestone liefert CLI-Convenience und einen visuellen Remote-Indicator im Titlebar.

**Milestone 6** gibt Splitty semantisches Verständnis für Terminal-Inhalte: Shell-State via OSC 133, app-spezifische Output-Parser, und native Agent-Integration. Nutzt das Notification-System aus Milestone 2 als Delivery-Kanal. OSC-133-Parsing und bash/zsh-Integration existieren bereits; der Draft-Change trennt Erledigtes und Offenes.

**Milestone 7** erschloss entfernte Hosts über SSH: Installation, Handshake, Bridge, Remote-Screens und Port-Weiterleitung. Der Browser-Zugang und `splitty connect` sind seit 2026-11-15 entfernt (`remove-browser-access`); die native App öffnet Host-Screens über ihren Hub. Der Host-Daemon nutzt private Unix-Sockets und öffnet keinen TCP-Listener für den Terminaldienst. Die archivierten Schritte oben bleiben als Historie erhalten.

**Milestone 8** trennt den Besitz der Prozesse vom Server. Heute hält der Daemon jedes PTY selbst; endet er (Stop, Update, Absturz), legt der Kernel alle Terminals auf, und der Neustart startet nur frische Shells. `terminal-attach` macht zuerst ein beliebiges Terminal zu einem weiteren Client einer Session (wie `tmux attach`), über die schon bestehende Authentisierung der Remote-Bridge. `session-keepers` gibt dann jeder Session im Daemon-Modus einen kleinen Keeper-Prozess (wie dtach oder shpool), der Prozess und PTY hält; der Daemon ist nur noch sein Controller und übernimmt laufende Keeper beim Start. `keeper-host-updates` sagt es schließlich den Clients: Update-Warnungen nennen endende Panes nur noch bei Daemons ohne Keeper, `splitty connect` aktualisiert einen älteren Host ohne Verlust, und die Desktop-App startet nach einem Absturz den Daemon, der die wartenden Sessions übernimmt. Embedded-Server bleiben, wie sie sind: Persistenz ist weiterhin eine Eigenschaft des Modus.

---

## In Vorbereitung (100er)

Ideen und Features, nicht fest eingeplant, aber vorsortiert. Ausgearbeitete Vorhaben sind Draft-Changes in `openspec/changes/`.

| # | Vorhaben | Status | Voraussetzung |
|---|-----------|--------|---------------|
| 101 | [Multi-Attach](../openspec/changes/multi-attach/proposal.md) | Draft | Fix für den PTY-Reader (Fundliste) |
| 102 | [Cloud Demo Platform](102-cloud-demo.md) | Obsolet (2026-11-15, `remove-browser-access`): kein Browser-Zugang | — |
| 103 | [Notes & Tags](../openspec/changes/notes-and-tags/proposal.md) | Draft | Milestone 1 |
| 104 | [MCP Server](../openspec/changes/mcp-server/proposal.md) | Draft | Fixes für Session-Output (Fundliste) |
| 105 | [splitty open](../openspec/specs/viewer-panes/spec.md) | ✅ Done (2026-11-06): Viewer-Panes | Milestone 1 |
| 106 | [CLI Control](../openspec/specs/managed-jobs/spec.md) | ✅ Done: Managed Jobs, Logs, Agent-Rechte | Milestone 1 + 5 |
| 107 | Remote Screens | → aufgegangen in Milestone 7 | |
| 108 | Session-Scratchpad | ✅ Done (2026-10-28) | Milestone 1 + 5 |
| 109 | [Workspace-Restore](../openspec/changes/workspace-restore/proposal.md) | Draft | Milestone 1 + 5, Session-Status und Pane-cwd im Modell (Fundliste) |
| 110 | [WSL-Installer teilen](../openspec/changes/wsl-install-shared/proposal.md) | Draft | Windows-Tests (CI oder Windows-Rechner) |
| 111 | [Review-Pane](../openspec/specs/viewer-annotations/spec.md) | ✅ Done (2026-11-06): Annotationen, Threads mit Antworten von Agents, `splitty review` | 105 |
| 112 | Client-Kern und Fachlogik im Server | Obsolet (2026-11-15, `remove-browser-access`); Server-Schritte 1–4 archiviert, Web-Client und Draft entfernt | — |
| 113 | [Mikrofon für Hosts](../openspec/changes/remote-microphone/proposal.md) | Draft | Milestone 7 + 8 |
| 114 | [Terminal-Bell](../openspec/changes/terminal-bell/proposal.md) | Draft | — |
| 115 | [Weitere Renderer](../openspec/changes/viewer-renderers/proposal.md) | Draft | 105 |
| 116 | [Dateien schnell bearbeiten](../openspec/changes/viewer-quick-edit/proposal.md) | In Arbeit | 105 |
| 117 | [Diffs reviewen](../openspec/specs/viewer-panes/spec.md) | ✅ Umgesetzt (2026-12-29) für Git, `.diff` und `.patch` | 105 + 111 |
| 118 | [HTML mit Skripten in einer Sandbox](../openspec/specs/viewer-panes/spec.md) | ✅ Umgesetzt für Windows und macOS (2026-12-24), Linux offen | 105 |
| 119 | [Web-View für Dev-Server](../openspec/specs/page-panes/spec.md) | ✅ Umgesetzt für Windows und macOS (2026-12-25), Linux offen | 105 + Milestone 7 |
| 120 | [Native UI mit GPUI](../openspec/changes/native-ui-gpui/proposal.md) | Standard-Desktop-App der Releases (Windows, macOS Apple Silicon und Intel, Linux x86_64), Tauri-Shell und Web-Client entfernt (`remove-tauri-shell`, `remove-browser-access`, 2026-11-15): lokaler/Remote-Workspace, Drawer und Animationen, Screen-Reihenfolge, Settings, Hosts, ausgehende Ports und Aktivitätsanzeigen unter Linux geprüft; native Windows-Activity-Vorschau mit Hardwaregrafik und Drawer-Radnavigation geprüft | Settings-Parität, weitere Menüaktionen, tatsächliche Host-Updates sowie verbleibende Plattform- und Cutover-Prüfungen offen |
| 121 | [Theme-Formate von Toolkit und Ghostty](../docs/themes.md) | ✅ Done (2026-11-12): native App lädt GPUI-Kit-Themes und Ghostty-Paletten direkt (gebündelt und aus dem Themes-Ordner), eigene Themes portiert, Terminal-Palette je Hell/Dunkel | 120 |
| 122 | [Native Remote-UX](../openspec/changes/native-remote-ux/proposal.md) | In Umsetzung: Host-Browser, Drawer, Gruppen-Drag und getrennte lokale Port-Einstellungen; Mockup als Referenz | 120; gemeinsame Remote-Dienstnamen als eigener Protokollschritt |
| 123 | [Natives Windows ohne WSL](../openspec/changes/native-windows-without-wsl/proposal.md) | Draft: Hosts direkt über das Windows-`ssh.exe`, ohne lokales Backend | 120 |
| 124 | [Ein Backend für mehrere native Fenster](../openspec/changes/native-windows-one-backend/proposal.md) | Draft: ein zweiter Start öffnet ein Fenster in der laufenden App | 129 |
| 125 | Stabilität und Programm-Status: [Terminal-Modi im Replay](../openspec/specs/terminal-sessions/spec.md) ✅ (2026-11-12), [Test über Versionen hinweg](../crates/splitty-server/tests/version_skew.rs) ✅ (2026-11-12), [Programm-Status](../openspec/specs/program-status/spec.md) ✅ (2026-11-12) | Paket 1 von 3, drei Changes in dieser Reihenfolge, umgesetzt; Programm-Status (OSC 7501) aus Milestone 6 Ebene 2 herausgelöst, Claude Code und Codex melden ihn schon. Kontrollgruppe pro Session nach 128 ausgelagert | Milestone 2 |
| 126 | [Terminal-Zustand auf dem Server](../openspec/specs/terminal-sessions/spec.md) | ✅ Umgesetzt (2026-12-19). Emulator pro Session, geordnete Größenänderungen und Wiederherstellung per Snapshot. Pane-Inhalt über CLI und Control-API als Folgearbeit | 125 |
| 127 | [Plugin-System](../openspec/changes/plugin-system/proposal.md) | Draft, Paket 3 von 3: Beiträge ohne Laufzeit, dann eingebettete Skriptsprache, Komponenten aus Skripten; Web-Panes brauchen eine eingebettete Engine (2026-11-15, `remove-browser-access`) | 126 für Pane-Inhalte, sonst unabhängig |
| 128 | [Kontrollgruppe pro Session (Linux)](../openspec/changes/session-control-groups/proposal.md) | Draft, zurückgestellt (2026-11-12), bis ein OOM-Kill Sessions tatsächlich gemeinsam beendet: jede Session in einem eigenen systemd-Scope, damit ein OOM-Kill nur sie trifft; Desktop zuerst, Hosts nur, wo der User-Service-Manager Logouts überlebt | — |
| 129 | [Mehrere Fenster in der nativen App](../openspec/specs/desktop-windows/spec.md) | ✅ Done (2026-11-22): ein Prozess mit mehreren Fenstern über einen Client (ein lokaler Service, eine Verbindung pro Server); jeder Screen gehört genau einem Fenster und wechselt das Fenster ohne Server-Operation und mit seinem Terminal-Zustand. Unter Linux in echten Fenstern per Smoke-Lauf geprüft; Tasten und Maus im zweiten Fenster, macOS und Windows sind nicht gesehen. Offen: Ziehen über Fenstergrenzen, Fenster beim Start wiederherstellen, zweiter Start (124) | 120 |
| 130 | Lokale Screens nach dem Beenden weiterlaufen lassen | Umgesetzt (2026-12-19) und mit 133 wieder entfernt (2027-01-01): gebraucht wird der Zugriff von einem anderen Gerät aus, nicht das Weiterlaufen | 8, 120, 126 |
| 131 | [Diktat](../openspec/changes/dictation/proposal.md) | ✅ Umgesetzt für Windows und Linux (2026-12-30), macOS und Wayland noch ohne Test mit echtem Mikrofon: sprechen statt tippen in Chats, Textfeldern und Terminals, mit eigenem OpenAI-Key | 120 |
| 132 | [Assistent](../openspec/changes/assistant/proposal.md) | ✅ Umgesetzt (2027-01-01), experimentell und aus, bis man ihn einschaltet: Assistent zum Sprechen und Tippen, der Screens, Agents und Programme bedient, mit eigenem OpenAI-Key; macOS noch ohne Test mit echtem Mikrofon | 131 |
| 133 | [Offene Screens von einem anderen Gerät aus](../docs/open-screens.md) | ✅ Umgesetzt (2027-01-01): wer sich per SSH verbindet, sieht auch die Screens der offenen App, ohne Vorbereitung und in den Einstellungen abstellbar ([Bedienung](../docs/open-screens.md)); löst das Weiterlaufen nach dem Beenden (130) ab | 7, 130 |

**101** macht mehrere gleichzeitige Clients am selben Screen verlässlich. Verbinden können sie sich schon heute (Single-Attach wurde im März 2026 entfernt); es fehlen Layout-Sync für alle Ops, Reihenfolge und Input-Routing. Geteilte Output-Streams (`fix-pty-reader`) und die Resize-Policy (`pty-size-policy`: kleinste Größe der aktiven Clients, sichtbare Markierung, Übernahme) sind erledigt.

**102** ist obsolet (2026-11-15, `remove-browser-access`): die gehostete Browser-Demo hat keinen Client mehr. Die ursprüngliche Idee bleibt im Milestone-Dokument als Historie.

**103** leichtgewichtiges Notiz-System mit Tag-System das Notes, Screens und Templates lose verbindet.

**104** MCP Server: Splitty als Tool für AI Agents exponieren. Agents können Terminals lesen, Input senden, Workspaces verwalten.

**105** `splitty open <file>` zeigt eine Datei in einem Viewer-Pane neben dem Terminal: Markdown und HTML gerendert, ohne Skripte und ohne Frames, Code und Text mit Syntax-Highlighting, Bilder. Gelesen wird über die Verbindung des Fensters, also genauso auf Hosts, und das Pane folgt Änderungen der Datei. Eine Terminal-Auswahl öffnet sich über das Kontextmenü als Text im Viewer. Ordner, `--editor` und `--with` gehen weiter an VS Code oder Zed. Weitere Formate und ein Overlay sind 115.

**106** ergänzt die bestehende CLI um sichtbare Hintergrund-Jobs (`run`, `jobs`, `logs`, `inspect`, `input`, `stop`, `forget`) und begrenzte Agent-Zugänge. Prozesse und Output bleiben beim Splitty-Server, wenn Claude neu startet. `wait` meldet, wann ein Programm fertig ist oder eine Antwort braucht, und `--host` führt dieselben Befehle auf einem Host aus. MCP kann dieselbe API später nutzen. Weitere CLI-Conveniences (`--command`-Sugar, `-v`, Uptime, Completions) bleiben Folgearbeit. Anleitung: [Managed Jobs](../docs/cli-jobs.md).

**107** ist in Milestone 7 (Remote Development) aufgegangen, siehe oben.

**108** ein Notizfeld pro Terminal-Session, im Pane einklappbar: vorbereitete Prompts und Merkzettel für eine laufende Agent-Session, ohne Texteditor daneben. Lebt so lange wie die Session (im Daemon-Modus auch über einen Neustart), Markierung im Tab, Rückfrage beim Schließen. Bewusst getrennt von 103: dort dauerhafte Notizen mit Tags, hier ein Zwischenspeicher, der fest an die Session gebunden ist.

**109** stellt beim Start der App den letzten Workspace wieder her, wie klassische Terminals ihre Fenster und Tabs: Screens, Layout, Arbeitsverzeichnisse und Claude-Code-Sessions per `claude --resume <id>` samt Berechtigungsmodus. Andere Befehle werden nur vorgetippt, nicht ausgeführt. Funktioniert auch ohne Daemon, also auch in der Windows-App. Die Conversation-ID meldet ein opt-in Claude-Code-Hook über den Control-Socket. Ergänzt Daemon und 107, die Prozesse weiterlaufen lassen, statt sie neu zu starten.

**110** installiert das WSL-Backend der Windows-App mit dem Installer aus `splitty-remote` (über `wsl.exe` statt `ssh`), in dieselben Versionsverzeichnisse mit Aufräumen. Zurückgestellt aus `remote-install` (D7), weil es sich hier nur typprüfen, nicht unter Windows testen lässt.

**111** Annotationen in Viewer-Panes: Passagen im gerenderten Text oder in der Quelle kommentieren oder eine Änderung vorschlagen (ein leerer Vorschlag heißt Löschen), auch auf Terminal-Auswahlen wie der Antwort eines Agents. Jede Annotation hat eine Nummer und einen Thread mit Antworten. Die Annotationen liegen mit dem Pane auf dem Server, überstehen Reload und Daemon-Neustart und werden nach Änderungen der Datei über ihr Zitat wiedergefunden, eine umformulierte Passage über Ähnlichkeit und als geändert markiert. Gesammelt gehen sie als Markdown-Review an ein Terminal, standardmäßig das, aus dem der Viewer geöffnet wurde: als Paste ohne Enter, als Datei mit eingefügtem Pfad oder ins Scratchpad; Kopieren und Speichern gehen auch. Senden markiert, was das Review enthielt, als übergeben, statt es zu entfernen; Erledigtes wird aufgelöst und eingeklappt. Agents lesen mit `splitty comments` nur, was der User übergeben hat, und antworten mit `splitty comments reply` im Thread, als Text mit dem Titel ihres Panes. `splitty review` zeigt eine Datei oder einen Plan von der Standardeingabe (als Markdown gerendert) und wartet auf Approve oder das Review des Users, etwa in einer Plan-Schleife oder einem Hook. Ohne MCP-Anbindung (104); Diffs sind 117, Bearbeiten ist 116.

**112** ist obsolet (2026-11-15, `remove-browser-access`): der Web-Client ist entfernt und der Draft `frontend-client-core` gelöscht. Die vier Server-Schritte sind seit 2026-11-06 archiviert: `server-templates` (Templates anwenden und extrahieren), `server-derived-pane-state` (Screen-Namen, Pane-Titel, Busy-Flag, Close-on-Exit, Replay-Filter), `settings-authority` (Defaults, Grenzen, Validierung, Änderungs-Event) und `hub-host-decisions` (Update-Angebot, Retry, Host-Verzeichnis, Katalog, Forward-Feed). Der native Client-Kern bleibt UI-frei; seine Weiterentwicklung folgt den konkreten nativen Funktionen.

**113** macht Spracheingabe wie Claude Codes `/voice` in Panes auf Hosts möglich, ohne PulseAudio, SoX oder eigenes SSH-Forwarding. Pro Host schaltet man das Mikrofon einmal frei. Splitty-Sessions auf dem Host finden dann ein SoX-kompatibles `rec` im `PATH`. Das ist nur ein Link auf das schon installierte Splitty-Binary, installiert wird nichts. Dieses `rec` fordert das Audio über die bestehende Verbindung beim Fenster an. Das Mikrofon öffnet nur für das fokussierte Pane eines fokussierten Fensters und nur, solange aufgenommen wird; das Pane zeigt das an. Ein Wechsel zwischen zwei Agent-Panes braucht keinen Schritt, das neu fokussierte Pane übernimmt das Mikrofon. Lokale Panes nehmen schon heute selbst auf (unter Windows über WSLg).

**114** reagiert auf die Terminal-Bell (BEL), mit der Werkzeuge wie Claude Code „fertig“ oder „wartet“ melden. Der Server erkennt sie schon und schickt `bell` an die Fenster, das Fenster loggt sie bisher nur. Geplant sind eine Markierung am Tab (wie bei ungelesenen Benachrichtigungen) und optional ein Ton oder eine Benachrichtigung. Alles passiert im Fenster selbst, darum funktioniert es für jeden Host ohne Audio über die Verbindung. Ob auch OSC-Benachrichtigungen (9, 99, 777) dazukommen, wird entschieden, wenn der Change dran ist.

**115** weitere Renderer für Viewer-Panes: Mermaid- und Graphviz-Diagramme (als Fence in Markdown und als Datei), PDF über pdf.js, CSV und TSV als Tabelle, `--format` für mehrdeutige Endungen und `splitty open --overlay` als schnelle Vorschau über dem aktuellen Pane. Ohne Renderer, die den Code eines Dokuments ausführen (dafür legt 118 die Sandbox an), und ohne URLs und Dev-Server (119).

**116** einfaches Bearbeiten kleiner Textdateien im Viewer-Pane (Agent-Anweisungen, Konfiguration, Prompts), gespeichert über die Verbindung des Fensters. Ein Speichern wird abgelehnt, wenn sich die Datei seit dem Laden geändert hat, da der Agent sie gleichzeitig bearbeiten kann. Bewusst ohne Language Server, Extensions und projektweite Suche; dafür bleibt `splitty open --editor`.

**117** zeigt `.diff` und `.patch` als Dateien im Viewer. Über das Terminalmenü oder `splitty diff` lassen sich Änderungen im Repository eines Panes prüfen (Arbeitsverzeichnis, Index oder Vergleich mit einem Commit). Kommentare beziehen sich auf Datei, Seite und Zeile und lassen sich wie in 111 ans Terminal übergeben. Der Server ruft dafür nur lesende `git`-Befehle mit festen Argumenten auf und schaltet Repository-Einstellungen ab, die Befehle ausführen könnten. Auf demselben Weg zeigen Dateien und der Dateiexplorer, was seit dem letzten Commit geändert ist: Marken neben der Quelle, ein Diff der einzelnen Datei und eine Liste der geänderten Dateien. Auf einem Branch beginnt der Vergleich dort, wo er abgezweigt ist, und zeigt damit auch, was schon committet ist. Im Pane lässt sich der Anfang wechseln, und gesehene Dateien lassen sich abhaken.

**118** führt freigegebene HTML-Dokumente mit ihren Skripten in der Viewer-Pane aus, unter Windows und macOS in der Web-Engine des Systems (WebView2, WKWebView). Die Freigabe gilt für eine Datei oder ein Verzeichnis im aktuellen Fenster bis zum Verbindungsende. Der Dienst liefert lokale Skripte, Stylesheets, Schriften und Bilder aus diesem Bereich. Netzwerkzugriffe bleiben gesperrt. Der automatische Start nach der Freigabe lässt sich abschalten. Für Kommentare kommt die gerenderte Ansicht nach vorn. Unter Linux können freigegebene Berichte lokale Bilder zeigen. Die Ausführung von Skripten bleibt dort offen.

**119** zeigt Webseiten in einem Pane, vor allem die eines Dev-Servers, unter Windows und macOS in der Web-Engine des Systems und mit deren eigenem Hot Reload. `localhost` meint den Rechner des Panes; bei einem SSH-Host lädt das Fenster die Seite über dessen Port-Weiterleitung. Was ein Programm auf einem Host öffnet, wartet auf einen Klick. Offen ist Linux wie bei 118. Das Öffnen weitergeleiteter Ports im Systembrowser bleibt vorhanden.

**120** ist der native Rust-Client auf GPUI, seit `native-default-desktop` die Desktop-App der Releases. Er zeichnet den gemeinsamen Mux-Baum direkt und trennt Client-Zustand, native Laufzeit, Terminal-Emulation und Darstellung. Die Tauri-Shell um den Web-Client wurde zuletzt mit v0.3.0 veröffentlicht und in `remove-tauri-shell` (2026-11-15) entfernt; Windows ohne WSL hat bis `native-windows-without-wsl` keine Desktop-App. Der Web-Client und der Browser-Zugang sind in `remove-browser-access` entfernt (2026-11-15); der Abbau ist beschlossen und umgesetzt. Die Server-Schritte aus 112 sind bereits gemeinsam nutzbar; weitere Client-Regeln werden anhand ihrer tatsächlichen Zuständigkeit geprüft, bevor eine zweite Implementierung entsteht. Die nativen Bridges bleiben für veröffentlichte Clients kompatibel; eine WASM-Schicht ist nicht geplant. Weitere Plattformprüfungen der nativen Pakete folgen mit den ersten Release-Läufen.

**121** macht Terminal-Paletten im Format von Ghostty als Terminal-Themes verfügbar. Ghostty bringt sie aus der Sammlung iTerm2-Color-Schemes mit, die unter MIT steht und mehrere hundert Paletten enthält. `terminal.theme` kann schon die Terminal-Farben eines beliebigen Themes wählen und lässt das UI-Theme unverändert. Heute braucht dafür aber jede Palette ein von Hand geschriebenes Splitty-Theme samt Palette für die UI-Farben. Der Change entscheidet, ob Ghostty-Dateien im Theme-Ordner direkt gelesen werden, eine Auswahl mitgeliefert wird oder die ganze Sammlung. Er entscheidet auch, ob die Paletten nur fürs Terminal gelten oder auch als UI-Themes taugen. Paletten mit eigener Lizenz werden vor dem Mitliefern geprüft.

**131** schreibt Gesprochenes dorthin, wo die Tastatur ist: in einen Chat, ein Textfeld oder ein Terminal. Die Taste wird gehalten oder angetippt, der Text erscheint beim Sprechen, und abgeschickt wird nichts von allein. Die Erkennung läuft über den Dienst von OpenAI mit dem Key des Nutzers; ohne Key bleibt das Mikrofon zu. Namen von Screens und Sessions helfen bei der Erkennung. Eine Erkennung auf dem Rechner selbst kann später an dieselbe Stelle treten. Getrennt von 113, das ein Mikrofon für Programme auf Hosts anbietet.

**132** ist ein kleines Feld über dem Workspace, in das man tippt oder spricht: Screen öffnen, einem Agent schreiben, Programme in einem neuen Screen starten. Der Assistent arbeitet mit den Daten, die Splitty ohnehin hat, ohne Bilder des Bildschirms, und sagt nur, was man nicht selbst sieht. Nachrichten und Befehle warten auf eine Bestätigung, die Splitty selbst verlangt. In den Messungen lag die Zeit bis zur Aktion bei rund 0,8 Sekunden.

**133** macht die Screens der offenen App von einem anderen Gerät aus erreichbar. Vorher führte SSH nur zum Daemon eines Rechners, und an einen Screen der App kam man nur, wenn man ihn vorher behalten hatte (130), und dann nur über die CLI. Jetzt nennt der Rechner beides: die Screens der offenen App und die des Daemons. Ein Screen bleibt bei dem Dienst, der ihn gestartet hat, übergeben wird nichts. Der Zugriff ist von Anfang an eingeschaltet und lässt sich in den Einstellungen abstellen. Das Weiterlaufen nach dem Beenden ist im selben Release entfallen.
