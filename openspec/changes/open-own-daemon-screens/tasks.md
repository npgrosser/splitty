# Tasks

## 1. The own machine as a target

- [x] 1.1 The reserved target beside SSH destinations, and its commands and bridge without `ssh`, with a clean environment (unit: `splitty-remote`)
- [ ] 1.2 The hub connects to it, never installs or starts a daemon for it, and refuses forwards and shares (in-process: `hub`)

## 2. The offer

- [ ] 2.1 A running daemon with its Screens in the directory, without those that this app has handed over (in-process: `hub/directory.rs`)
- [ ] 2.2 Drawer and Hosts page: the offer, opening one or all, names (view tests)

## 3. Ports and links

- [ ] 3.1 Links, pages and the list of ports open directly (unit: `splitty-client-core`; view tests)

## 4. Completion

- [ ] 4.1 A real daemon and a second client (smoke: `tests/remote_connect.rs`; only a real process shows that no login and no `ssh` is needed)
- [ ] 4.2 Guide, architecture document, open decisions with the change of NCT-10
- [ ] 4.3 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 4.4 Final checks (AGENTS.md, Checks)
