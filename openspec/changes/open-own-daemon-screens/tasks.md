# Tasks

## 1. The own machine as a target

- [x] 1.1 The reserved target beside SSH destinations, and its commands and bridge without `ssh`, with a clean environment (unit: `splitty-remote`)
- [x] 1.2 The hub connects to it, never installs or starts a daemon for it, and refuses forwards and shares (in-process: `hub`)

## 2. The offer

- [x] 2.1 A running daemon with its Screens in the directory, without those that this app has handed over (in-process: `hub/directory.rs`)
- [x] 2.2 Drawer and Hosts page: the offer, opening one or all, names (view tests)

## 3. Ports and links

- [x] 3.1 Links, pages and the list of ports open directly (unit: `splitty-client-core`; view tests)

## 4. Completion

- [x] 4.1 A real daemon beside the app's service (smoke: `tests/daemon_lifecycle.rs`; only the real binary finds the daemon by its record, is its bridge, and shows that no `ssh` is started)
- [x] 4.2 Guide, architecture document, open decisions with the change of NCT-10
- [x] 4.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewed: the integrated range up to `c7985d92`, recheck at `ce7e0b51`, by a reviewer of another model family that built nothing. Probes: saved rules for the reserved target, an incompatible daemon, a stalled local command, a typed `this-computer`, directory replies read by the previous client.
  - Result: eight findings, all confirmed and fixed (saved rules, typed target, limits of the directory, older clients, usability of the daemon, commands that outlive their shell, place of an updated server, SSH path and editor). The recheck confirmed seven. The eighth remained for builds without a server payload; an update there now uses the server in the `PATH` or fails, as on a host. The lead covered this with a regression test in `install.rs`, without a third review round.
- [x] 4.4 Final checks (AGENTS.md, Checks)
  - Two tests failed once while other suites ran beside them (a busy executable, a port still held) and passed when their whole programs were repeated.
