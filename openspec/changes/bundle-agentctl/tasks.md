## 1. CLI and chat

- [x] 1.1 Print a minimal offline skill, keep the guide versioned and add the conditional cross-tool pointer.
- [x] 1.2 Embed the messaging commands, exact addressing and offline help. Refuse live operations under job grants.
- [x] 1.3 Recognize literal bundled commands in chat. Update the CLI, chat and vendor documentation, architecture model and open decisions.

## 2. Verification

- [x] 2.1 Unit and in-process tests for guide and skill output, CLI parsing, caller and recipient identity, send and ask, missing recipients, uncertainty and literal chat evidence. Extend the existing offline and packaged CLI smoke tests for the real command, lookup and scope guard.
- [x] 2.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Claude Opus 5.6, independent of the GPT builder, reviewed the integrated CLI, adapters, chat, tests, documentation and spec deltas against `545d9f1f`.
  - In an isolated home with a missing grant, invalid adapter settings and absent input, `splitty agentctl --json ask claude:missing --file absent` was expected to refuse before discovery or file access. It exited 2 with `scope_denied`, empty stderr and no writes. The owner control reached the missing file and returned `invalid_input` with `request_sent: false`. Guide and skill output still worked under the grant.
  - The lead accepted the result. The probe confirms the guard order. No findings or blockers required a recheck.
- [x] 2.3 Run the pre-merge checks in AGENTS.md including the GPUI view tests and OpenSpec validation.
  - Formatting, Clippy, workspace tests, all 892 GPUI tests with view support, the CLI check without default features and both OpenSpec validations passed. The full workspace rerun used `umask 077` for the [existing fixture permission issue](../../../docs/issues/openspec-baseline-findings.md).
  - An isolated process check ran the built CLI against a simulated Codex control socket and Claude Code inbox. The message included the detected sender, preserved stdin and reached the inbox once. A missing recipient produced no second delivery.
