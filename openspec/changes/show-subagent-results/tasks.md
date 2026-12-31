# Tasks

## 1. Evidence in the selected conversation

- [x] 1.1 Read dated subagent results for Claude Code, Codex and OpenCode and document the adapter extensions. Unit tests cover real record shapes, repeated runs, interruption, failure, unrelated records, waiting and the Antigravity fallback.
- [x] 1.2 Carry bounded results on the private frame. Update docs/protocol.ts, architecture/agent.c4 and docs/architecture.md. Extend unit and in-process host checks for scope, refresh, absent fields and oversized frames.

## 2. Presentation

- [x] 2.1 Add the enabled-by-default agent preference and update docs/protocol.ts. Extend settings unit and in-process tests for defaults, changes and persistence.
- [x] 2.2 Place outcomes in the chat and open readable children. Update architecture/gpui.c4 and docs/agent-sessions.md. Unit and in-process GPUI tests cover placement, duration, refresh, the visibility setting, mixed tools and messages, and scoped read-only navigation with a draft.

## 3. Integration

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 3.2 Run the full pre-merge checks once per AGENTS.md including the GPUI view tests and OpenSpec validation.

### Review evidence for 3.1

- Claude Opus 5.6, independent of the GPT builder, reviewed the integrated changes against 446a8f37 including the new rendering module and OpenSpec artifacts.
- The reviewer chose to check a child finishing with unchanged parent history. Both the stable history and direct child tests passed separately, as did four adapter and nine GPUI tests. Inspection found the combination missing. The parent revision covered no child state, yet reuse copied the old outcomes.
- Fix now. The combined in-process test `an_opencode_subagent_finishes_without_changing_parent_history` initially got no outcome when success was expected. Recomputing results from the current listing on a cache hit passes the success, failure and removal cases with one history read.
- Fix alongside. Keep dated results between retained messages on scroll, without duplicates or transfers across a gap. Accept a Claude failure reason after the summary verb and discard its text, including quoted names. A synthetic fixture covers the longer failure shape. No matching native transcript was available. Format the changes and exclude the generated vendor lockfile.
- Focused recheck passed for seven host tests, five adapter and watch tests and nine chat and reading tests. No blocker remains.

### Checks for 3.2

The integrated branch passed formatting, workspace Clippy with warnings denied,
the architecture checks, 884 GPUI view and unit tests, 25 main specifications
and strict validation of both changes. The workspace run reported two
[known intermittent failures](../../../docs/issues/openspec-baseline-findings.md#flaky-tests),
the slow Ports worker deadline and immediate SSH exit diagnostics. Both affected
test binaries passed in full with two threads, 526 client and 166 remote tests.
