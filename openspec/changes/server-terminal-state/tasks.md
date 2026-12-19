# Tasks

## 1. Server and desktop

- [x] 1.1 Maintain bounded terminal state per session and unit-test snapshots, continuation and legacy fallback.
- [x] 1.2 Confirm keeper resizes in output order with compatibility and failure tests (unit and in-process).
- [x] 1.3 Negotiate ordered attach and resync. Test unattended output, rapid changes, isolated recovery and legacy replay in process.
- [x] 1.4 Restore native views on background return. Test replay suppression, return without resize and fallback in the client and GPUI test harness.
- [x] 1.5 Update architecture/*.c4, docs/architecture.md and docs/protocol.ts.

## 2. Verification

- [x] 2.1 Run targeted unit and in-process tests for the changed paths.
- [ ] 2.2 Independently review the integrated result across model families. Record the probe and decisions and recheck blockers.
- [ ] 2.3 Run cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace, cargo test -p splitty-gpui --features ui-test-support and openspec validate --specs.
