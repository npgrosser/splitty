# Chat events

## 1. Provider evidence

- [x] 1.1 Normalize native activity metadata in the existing reads. Adapter unit tests cover successful and unsuccessful background commands, explicit and automatic decisions, interruptions, failed turns, compaction, review, undated events, missing evidence and privacy.
- [x] 1.2 Share host bounds and ordering for the two optional lists. Update docs/protocol.ts, architecture/agent.c4 and docs/architecture.md. Extend host unit and in-process tests for refresh, older frames, omissions and capacity.

## 2. Chat

- [x] 2.1 Give additional events a separate visibility preference, keep propagation with the panel owner and update docs/protocol.ts. Extend settings unit and in-process tests for defaults and independent changes.
- [x] 2.2 Combine time placement, grouping and scroll retention with existing results. Update docs/agent-sessions.md and architecture/gpui.c4. Extend GPUI unit and in-process tests for mixed events and tools, filters, refresh, visibility, grouping and turn boundaries.

## 3. Integration

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 3.2 Run the full checks in AGENTS.md including GPUI view tests, OpenSpec and the architecture check before merging.

### Review evidence for 3.1

- Claude Opus 5.6, independent of the GPT builder, reviewed the working tree against 446a8f37 with the earlier subagent results integrated. The review covered the provider, host and desktop paths, settings, retention, protocol and change documents.
- The reviewer chose the GPUI `subagent_results` tests. Both passed. They placed a compaction and a result between two tools, preserved all four visibility combinations, hid events in the prompt list and kept the failed command visible beside three folded successes. Six adapter tests and twelve host tests also passed.
- Fix now. The installed Claude Code 2.1.358 permission source documentation identifies a one-time grant as `user_temporary` and an explicit denial as `user_reject`. The latter was missing. A corrected fixture reproduced the omission. Permanent approvals can include later uses and stay hidden. No live refusal was needed for this check.
- Fix now. A test with a millisecond tie reproduced an OpenCode end before the last answer. Another reproduced a missing Codex interruption when the first visible message had finer time resolution. Prefer the actual turn, follow a tied answer for an unbound end and retain the same second at a page boundary only for a matching turn.
- Fix alongside. Shared IDs across Codex review transitions are unconfirmed in the provider. A synthetic shared ID reproduced the collision. Include the native item type in the event key to distinguish both transitions without losing refresh deduplication.
- Focused recheck passed for 70 adapter, 14 host and 10 GPUI tests, including the four regression cases. No blocker remains.

### Checks for 3.2

The integrated branch passed formatting, workspace Clippy with warnings denied,
the architecture checks, 884 GPUI view and unit tests, 25 main specifications
and strict validation of both changes. The workspace run reported two
[known intermittent failures](../../../docs/issues/openspec-baseline-findings.md#flaky-tests),
the slow Ports worker deadline and immediate SSH exit diagnostics. Both affected
test binaries passed in full with two threads, 526 client and 166 remote tests.
