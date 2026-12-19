# Tasks

- [x] 1.1 Start and resume a private desktop helper with selective shutdown and an unchanged ordinary startup.
- [x] 1.2 Implement on-demand daemon brokerage, eligibility checks, live catalog, terminal access, restart and return.
- [x] 1.3 Connect desktop launch options and in-pane CLI actions. Document the user path and architecture.
- [x] 2.1 Unit and in-process tests for invalid requests, eligibility, private access, and state transitions.
- [x] 2.2 Smoke-test two real desktop launchers, a daemon restart, lost response and cleanup. Only separate processes demonstrate independent lifetime.
- [ ] 2.3 Fix the [listener failures](../../../docs/issues/openspec-baseline-findings.md#desktop-handoff-listener-failures). Extend the process smoke test to verify survival and recovery after transient accept errors in the helper and broker.
- [ ] 2.4 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 2.5 Run the final checks in AGENTS.md after corrections, including GPUI UI tests and strict validation of this change.

## Review evidence

The initial checks passed on `42964d70`. A separate reviewer from the same model
family reproduced shell loss during owner negotiation. The lead confirmed the loss
after desktop exit with a retained Screen. Fix the helper now and the broker alongside.
Keep the [intermittent WSL timeout](../../../docs/issues/openspec-baseline-findings.md#flaky-tests)
in the backlog. The cross-family review and the focused regression check remain open.
