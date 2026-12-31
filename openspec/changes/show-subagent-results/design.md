# Show subagent results

## Context

The activity list groups idle, failed and unloaded sessions together. It can miss a whole run while the chat rests. A session can have more than one run. The same agent may still be available after answering.

## Goals / Non-Goals

Give a reader the ordering and outcome of a background run using only data already read for this view. Keep prompts, message searches, receipt checks, tool counts and current status independent. Leave older pages text-only.

## Decisions

1. Read native records in the owning adapter. For Claude Code, use the session's task notifications with an agent summary, task ID, status and timestamp. Ignore the queue copy, shell tasks, further waits, user text and examples. Take elapsed time from the usage trailer. Never import the result text, paths or instructions. Codex has explicit `subAgentActivity` items for completed and interrupted work. A call to send, wait or close can succeed independently of the child. Never copy other threads' answers. OpenCode can give the latest outcome and idle time of a direct child in its session list. Track changes to this pair even when polling misses the active state. A completed Antigravity planner step says nothing conclusive about the run.
2. Carry a bounded optional list separate from messages and tools on the existing frame. Use a provider record identity for replay, conversation identity for ownership and recorded time for order. Reuse the host's read on a stable revision and keep results through an early update for the same target. Discard optional results if the bridge is crowded. Never start a second reader for child histories. Timestamping an observed transition locally could place it hours late on reconnect.
3. Insert results in the gaps of the displayed recent messages alongside existing activity. Keep ordinary messages, tool groups, drafts and the return path intact. Revalidate exact native IDs and the current conversation before navigating. Render text as inert labels. Distinguish outcomes by words as well as color.
4. Use the existing desktop preference path for visibility. A local setting covers SSH chats without changing a host's settings or CLI behavior.

## Risks / Trade-offs

- A parent may record several versions of a notice. Accept only the native event and collapse repeated identities. Suppress unsupported or ambiguous variants.
- OpenCode supplies the latest known result per child. A reopened chat cannot reconstruct earlier runs from that listing. Bound results to the recent history and do not estimate elapsed time across reuse.
- Narrow panes and simultaneous finishes compete for space. Keep status legible, shorten labels and let the reader open known subagents. Keep a bounded set of results in retained message gaps while reading further up.

## Compatibility

Older hosts omit the optional field and older desktops ignore it. No new request or change to terminal delivery. Existing settings load the default when the key is absent. Removing the display feature requires no history migration.

## Architecture impact

Update descriptions of `agent_host`, `agent_api` and `gpui_workspace` in the agent and GPUI maps and the Agent session view section in docs/architecture.md. The existing settings and agent bridge relationships suffice.

## Provisional decisions

- **SSR-1** (2026-12-31, provisional, tbd) Enable `agents.showSubagentResults` by default with a single opt-out. Requiring opt-in would hide the context of background replies.
- **SSR-2** (2026-12-31, provisional, tbd) Limit the feature to outcomes available with the recent view. A complete history would need extra reads or storage.
- **SSR-3** (2026-12-31, provisional, tbd) Fold three or more consecutive successes less than a minute apart from the first one. Keep failures and interruptions visible.
