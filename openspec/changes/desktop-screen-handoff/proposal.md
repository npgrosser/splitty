# Proposal

> [Roadmap item 130](../../../roadmap/README.md), 2026-12-19. First delivery covers explicit local handoff and return in an opt-in desktop. The remaining product direction below includes later work.

## Why

A Screen of running terminals can turn into work that needs to continue from another device. Today the desktop owns its local PTYs until exit. A separate daemon on the same machine can keep its own sessions alive but cannot take over that Screen. Reopening its commands would lose the processes and could repeat side effects.

## Delivery boundary

Implement the first round trip on the private helper. Support an explicit desktop launch, in-pane commands, a real daemon broker, access to handed terminals over the CLI and resumption in another desktop after exit. Defer GUI drawer integration, transferring between simultaneously active desktop instances, and SSH discovery of private desktops without a prior handoff. No change to ordinary embedded startup.

## What Changes

- **Keep the desktop self-contained.** No installed service, autostart, daemon discovery or SSH setup for ordinary use. The app starts its own helpers on demand. On normal exit or loss of the desktop owner, untransferred local terminals and their helpers end. Closing one of several windows keeps today's window behavior.
- **Hand off one live Screen.** A local action makes a compatible daemon on the same machine and account responsible for the whole Screen, starting it on demand. Identify the target explicitly, including the WSL distribution on Windows. Keep the Screen visible in its window and preserve layout, tabs, floating panes, scratchpads, identities, PTYs, processes and current terminal state. The desktop can now exit. A second device can open the same Screen over SSH. Other Screens keep their lifetimes.
- **Take it back.** An explicit action on the destination desktop returns the Screen to that live instance. Explain that it will end with the desktop. Remove daemon restore authority and invalidate stale remote views. If other clients are active, require an explicit resolution before proceeding. No background import on startup.
- **Reach a running desktop without an earlier handoff.** A separate, locally enabled option, off by default, lets a same-account SSH client discover an opted-in desktop, work on its local terminals and request handoff from afar. Show desktop instances and daemon Screens separately. Opening a desktop view alone leaves its lifetime unchanged. Handoff remains available locally with this option off. SSH must reach the actual host environment, including the selected WSL distribution. No new public listener.
- **Withdraw access.** Stop new discovery and end active desktop access when disabled. Old handles cannot reconnect after revocation or instance replacement. This does not revoke ordinary SSH or access to Screens already transferred to the daemon.

## Scope and failure behavior

Start with whole Screens of ordinary interactive terminals. Reject a mixed or unsupported Screen as a unit, including managed jobs, viewer panes and terminals that cannot be transferred. Preserve ordinary local use when a helper or daemon is unavailable. Never restart a command to simulate transfer. No migration to another computer, automatic publication of local Screens, cross-account sharing, remote access through a sleeping PC or exposure of the desktop's other SSH connections.

Only one service can direct a Screen at a time. Before committing, reject a stale revision, incompatible peer, identity collision or concurrent close without changing ownership. During an uncertain outcome, block conflicting actions and resolve the original transfer by identity. After a successful handoff, even a crash or stale shutdown must not close the transferred PTYs, recreate a duplicate or allow input from the old controller. Preserve the existing lifetime rules on the side that owns the Screen after recovery.

## Capabilities

### New Capabilities
- `screen-handoff` covers whole-Screen transfer, return and recovery across local services.

### Modified Capabilities
- `server-modes`, `session-keepers` and `workspace-model` cover process lifetime, selective adoption and workspace authority.
- `client-connections`, `remote-hosts`, `remote-screens` and `desktop-windows` cover instance discovery, opt-in SSH access and keeping the view in place.
- `access-control`, `control-api` and `cli` cover remote permissions and commands issued inside a transferred shell.
- `terminal-sessions` and `mux-protocol` cover stream continuity and version negotiation.

## Impact

Keep old clients and daemons usable for their current functions. Negotiate new operations explicitly. A daemon can continue to serve its own Screens if desktop access is disabled. Related work includes `server-terminal-state`, `multi-attach`, `native-windows-one-backend` and `workspace-restore`. Each solves only part of the problem.

## Architecture impact

The native embedded runtime and WSL owner both use `LocalTerminals` today. Windows already has a separate owner process bound to the app's pipes. Linux and macOS run the service in the app process. Neither arrangement supports a surviving local Screen today.

### First experiment

Compare these approaches before choosing the process model.

1. **One private helper per desktop instance.** Start it with the app. Keep PTYs, the virtual terminals and layout together. On handoff, the helper changes which service controls the Screen and its lifetime. The daemon routes access to that Screen and can reconnect after a restart. On desktop loss the helper closes every untransferred Screen and releases desktop-only services. It exits when no owner needs it. This keeps the terminal parser intact, but a helper crash can affect several Screens. Test that the daemon can only act on its own Screens and that an idle daemon cannot keep a desktop helper alive.
2. **One keeper per transferable terminal.** This offers process isolation at the cost of more helpers and a coordinated change of controller across several PTYs. Preserve parser state and shell control routing separately. Today's keeper client attempts to reclaim a session after `TakenOver`. Its input queue can still write previously accepted data, and a close already admitted can race a new claim. A safe handoff needs to settle pending operations and retire the old controller before the new one can act.

Try the shared helper first on a Screen with two busy terminals and a second Screen that must stay local. Compare failure isolation, idle cost, recovery after desktop or daemon loss and cleanup on Linux, macOS and WSL. Existing pane and tab moves within one workspace must keep working. Determine how a returned Screen backed by a different helper can participate in those moves. Reject unsupported moves before changing either layout.

The design touches keeper, PTY and mux state in core, daemon restore and control routing in server, SSH transport in remote, and source identity and window routing in client-core and GPUI.

### Compatibility constraints

- Keep desktop helpers and any private keepers outside the daemon's general adoption, direct attach and destructive cleanup scans. A daemon can adopt unknown keepers without their panes. A separate directory alone still leaves a second hazard. The legacy restore path respawns ordinary sessions missing from its PTY manager. Keep references to externally managed Screens out of legacy respawn records, even across a late shutdown save or downgrade.
- On macOS, the SSH-installed server deliberately uses a different configuration directory from the desktop (`remote-hosts`, Host Server Apart From The Desktop App). Define how SSH locates the intended handoff target after the desktop exits. Preserve the separation of settings and sockets. Never silently substitute the default daemon or another running desktop.
- Remote desktop access requires prior local opt-in. The remote action can transfer a reachable Screen without prior selection at the PC. It cannot grant itself access. This governs Splitty operations within a trusted OS account. A shell with that account's privileges is outside this access boundary.

## Carried-over design notes

- 2026-12-18, `server-terminal-state`. A keeper retains bounded output without all earlier resize events. Replaying a suffix cannot reconstruct the full virtual terminal. Prove continuity across output and resize during handoff, including a wrapped ring and a partially received escape sequence.
- 2026-12-18, `desktop-screen-handoff`. Decide where one durable transfer decision lives, how it fences every pane and resolves a crash halfway through. Include source shutdown, simultaneous transfers, daemon restart and stale persisted workspace state.
- 2026-12-18, `desktop-screen-handoff`. Running shells inherit `SPLITTY_SOCK` at launch. Prove that in-pane commands follow the current owner after the original service exits, without broadening scoped job permissions.
- 2026-12-18, `desktop-screen-handoff`. Define the exact desktop access grant and revocation boundary before exposing discovery. A normal mux client can control the entire workspace. A filtered list alone cannot restrict access. Account for multiple instances and separate local-only settings, hub operations and credentials.

## Acceptance checks for the design

1. Start and quit offline without a daemon. Repeat with a separate daemon present. Verify that neither touches the other's sessions, including after a forced desktop exit.
2. Transfer a three-terminal Screen while it produces output, close the app, reconnect over SSH, restart the daemon and return the Screen to a new desktop instance. Check shell PIDs, pane and session IDs, layout, terminal content, input, CLI routing and final cleanup.
3. Interrupt each transfer phase and retry the same request. Block a PTY write, race a close with takeover and inject a late workspace save. Verify a single owner, no duplicated input or process and no partial Screen. Exercise downgrade and an old daemon's destructive cleanup in an isolated fixture.
4. With no prior handoff, verify disabled, enabled and revoked SSH access to the intended running instance. Exercise normal work and remote handoff. Verify that a stale connection cannot act after withdrawal and cannot reach unrelated desktop services. Reconnect after desktop exit with separate macOS configuration directories and with multiple WSL distributions.
5. Move a tab and a pane between local Screens before handoff and after return to another instance. Kill the shared helper during the experiment and compare the affected processes with a single keeper failure. Check that the last local or transferred Screen leaves no orphan helper.
