# Tasks

## 1. Server and desktop

- [x] 1.1 Maintain bounded terminal state per session and unit-test snapshots, continuation and legacy fallback.
- [x] 1.2 Confirm keeper resizes in output order with compatibility and failure tests (unit and in-process).
- [x] 1.3 Negotiate ordered attach and resync. Test unattended output, rapid changes, isolated recovery and legacy replay in process.
- [x] 1.4 Restore native views on background return. Test replay suppression, return without resize and fallback in the client and GPUI test harness.
- [x] 1.5 Update architecture/*.c4, docs/architecture.md and docs/protocol.ts.

## 2. Verification

- [x] 2.1 Run targeted unit and in-process tests for the changed paths.
- [x] 2.2 Independently review the integrated result across model families. Record the probe and decisions and recheck blockers.
- [x] 2.3 Run cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings, cargo test --workspace, cargo test -p splitty-gpui --features ui-test-support and openspec validate --specs.

## Integrated review

A non-builder from a different model family reviewed the combined changes
from `3063ca36` through `8cf3d11c`. No new blocker was confirmed.
The reviewer traced resize capability selection, successful resize ordering,
legacy fallback and rejection of capability loss on reconnect. An independent
empty-home discovery probe verified fail-closed behavior outside a desktop.
The lead verified unattended output after a real desktop exit and resume
with no manual resize on Linux and WSL. Keep the existing
[timeout and saved autowrap cases](../../../docs/issues/openspec-baseline-findings.md#terminal-sessions)
in the backlog.

Final formatting, workspace Clippy with warnings denied, workspace tests, GPUI view tests and strict change validation passed.
