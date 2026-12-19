# Tasks

- [x] 1.1 Start and resume a private desktop helper with selective shutdown and an unchanged ordinary startup.
- [x] 1.2 Implement on-demand daemon brokerage, eligibility checks, live catalog, terminal access, restart and return.
- [x] 1.3 Connect desktop launch options and in-pane CLI actions. Document the user path and architecture.
- [x] 2.1 Unit and in-process tests for invalid requests, eligibility, private access, and state transitions.
- [x] 2.2 Smoke-test two real desktop launchers, a daemon restart, lost response and cleanup. Only separate processes demonstrate independent lifetime.
- [x] 2.3 Fix the [listener failures](../../../docs/issues/openspec-baseline-findings.md#desktop-handoff-listener-failures). Extend the process smoke test to verify survival and recovery after transient accept errors in the helper and broker.
- [x] 2.4 Publish local-only handoff operations and document the protocol. Exercise stale target rejection and CLI interoperation in the process smoke test.
- [x] 2.5 Add the local Screen menu, confirmed state and Windows shortcut. Cover routing and availability in client unit and GPUI view tests.
- [x] 2.6 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 2.7 Run the final checks in AGENTS.md after corrections, including GPUI UI tests and strict validation of this change.

## Review evidence

The initial checks passed on `42964d70`. A separate reviewer from the same model
family reproduced shell loss during owner negotiation. The lead confirmed the loss
after desktop exit with a retained Screen. Both listeners now retry. A process smoke test verified recovery and unchanged shell identities after each failure.
Keep the [intermittent WSL timeout](../../../docs/issues/openspec-baseline-findings.md#flaky-tests)
in the backlog.

## Integrated review

A non-builder from a different model family reviewed the combined changes
from `3063ca36` through `8cf3d11c`. No new blocker was confirmed.
The reviewer ran `handoff list` in a fresh temporary home without a broker.
The command failed without output, files or sockets. Inspection confirmed
held-only discovery, stale request guards and private shutdown. The lead
verified private exit and retained PIDs with real launchers on Linux and WSL.
The listener regression passed on both paths.

Final formatting, workspace Clippy with warnings denied, workspace tests, GPUI view tests and strict change validation passed.
