# Working together

The lead owns the result, whether working alone or coordinating a team. These principles
apply to planning, implementation and review. [AGENTS.md](../AGENTS.md) defines Splitty's
OpenSpec workflow, test levels and checks.

## Decisions and communication

- Start with the requested outcome. A clear request authorizes the work it describes.
  Respect investigation-only requests. Ask only when a missing decision affects the outcome
  or exceeds that authority.
- The maintainer decides product direction, breaking changes to stored data or compatibility,
  spending and irreversible or external actions. The lead makes reversible engineering
  decisions and records provisional ones through OpenSpec. Explain material trade-offs
  and the strongest alternative.
- Keep updates short. Raise risks to data, running sessions or the machine promptly.
  Report what changed, what was verified, what remains uncertain and any decision needed.
  Distinguish a reproduced failure from a risk inferred from code. Say when a check was skipped.
- Keep the public record technical. Record decisions and their reasons without conversation
  transcripts, private paths or personal preferences.

## Planning and building

- Read the relevant specs, code and [backlog](#backlog). Locate where the system makes the
  decision that caused the problem. Fix it there and keep one authority for that decision.
- For changes involving ownership, timing, protocol or persistent state, use the OpenSpec
  design to explain failure modes, compatibility and how to prove the result. For a risky
  design, seek an independent challenge before building when available. Resolve competing
  designs by testing their assumptions against the use case.
- Preserve supported version combinations. When a client, daemon or keeper can outlive
  another component, define feature negotiation, fallback and what survives an upgrade.
  Exercise the relevant combinations with isolated test sessions.
- Work alone when coordination adds little. When delegating, give each builder the goal,
  constraints, exclusions and observable acceptance criteria. Give each module one writer
  at a time. Agree who integrates shared files and tests across boundaries.
- Choose models according to the task, available tools and explicit instructions. Give
  difficult work to a capable model. For repetitive work, check one representative change
  before expanding it. The lead integrates callers, docs, tests and architecture updates.
- Before choosing a model and thinking effort, look at current scores, cost per task and
  remaining quota where the environment provides them. The task decides first; small score
  differences decide nothing. The highest effort needs a stated reason, such as a design
  of unusual difficulty or a failed attempt one level below.

## Review

Every OpenSpec change and every substantial change outside OpenSpec requires one
independent review of the integrated result before completion. For work delivered in
pieces, review the whole feature after integration. Design challenges, component reviews,
self-review and passing checks leave this step open.

Use a reviewer who did not build the change and belongs to a different model family
from the builders. A fresh session with the same model family does not qualify. If no
permitted reviewer is available, report the gap and leave the task open. Only the
maintainer can grant an exception. Record any exception and label self-review explicitly.

Give the reviewer the intended behavior, exclusions and compatibility obligations.
The reviewer inspects the actual result and independently chooses and runs the smallest
probe of a relevant failure case. For workflow changes, exercise the workflow on a
disposable example. Report the expected and observed behavior.

Give this review its own unchecked item in `tasks.md`, after targeted tests and before
the final checks. Add it when resuming an older change that lacks it. Record the reviewed
revision or scope, reviewer independence, probe, result and lead decisions beside the
task. Link deferred issues to the [backlog](#backlog). Check the item only after the
evidence is present and all confirmed blockers have passed a focused recheck. Keep this
record technical and omit personal details. For work without OpenSpec, report the same
evidence in the handoff.

The lead checks claimed blockers against the code, reproduces them where practical and
decides each finding by impact, likelihood and recoverability. A severity label alone
cannot block a change.

| Decision | When to use it |
| --- | --- |
| Fix now | Credible risk of data loss, a security violation, broken compatibility, a regression in ordinary use, a silently wrong result or a defect the next work would depend on. |
| Fix alongside | Small, verified improvement in the same code that fits the current correction without another round. |
| Backlog | Real issue that can safely wait. Record its impact and how to check it. |
| Reject | Incorrect premise, duplicate or intentional behavior. Give a brief reason. |

Only confirmed blockers hold up the review verdict. A real structural problem such as
two competing owners of the same state deserves a fix or a backlog entry. In a review-only
task, report the decisions and leave the files untouched.

**Stop after the focused recheck.** Group corrections into one pass. Recheck the blockers
and run the relevant regression tests. Do not reopen the whole change for new suggestions.
If a blocker persists, revisit its cause and the design before trying another patch.
Report any unresolved blocker clearly. The usual pre-merge checks still apply.

## Backlog

The [existing findings file](issues/openspec-baseline-findings.md) is the shared backlog.
Read entries for the area being changed. Builders report deferred findings to the lead,
who updates the relevant section once. Include the date, related change if any, impact
and a concrete reproduction or next check. Update an existing entry when possible.
Mark resolved items with the fix. Link from the change to the entry because archived
changes stay local. Keep provisional decisions in [open decisions](../openspec/open-decisions.md)
and feature plans in OpenSpec.

## Evidence and safe operation

- For a bug, demonstrate the failure before fixing it when practical. Extend the smallest
  test that exercises the decision. Include the real integration boundary when routing
  matters. For example, background output should reach the desktop worker through the
  same binary frames as live output, with no resize to trigger recovery.
- Derive the expected result from the contract. State where a measurement came from.
  Use controlled event ordering for timing bugs where possible. Follow the
  [check schedule](../AGENTS.md#checks) and avoid duplicate heavy runs.
- Use temporary homes, sockets, PTYs and copies of data for tests. Keep live sessions,
  credentials and unrelated edits intact. Stop only processes started for the task,
  identified by their handles or PIDs. Keep secrets out of logs and reports.
