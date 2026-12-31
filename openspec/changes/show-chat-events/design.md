# Dated events in the recent conversation

## Context

The first set of historical records covers subagent runs. Tools are grouped in message gaps. The two have separate placement code and different refresh rules. A task list or a process sample only describes the present.

## Goals / Non-Goals

Explain a change of course at the time the provider recorded it. Keep the existing tool inspector, agent navigation and drafts. Exclude live status transitions, raw command or error text, a second reader, new notifications and writes to the providers.

## Decisions

1. Normalize explicit native records in their adapters. Claude notifications share an origin and ordered header. Use a shell description from a corresponding launch where available, never the command in the notification. Accept a decision attached to the result only from an explicit user source. Reject config defaults. Prefer a native compaction marker to recap text. Use exact interruption markers only. Codex exposes item kinds for compaction and review, command rejection and dated turn headers. OpenCode idle records include execution outcomes. Antigravity steps cannot establish these outcomes.
2. Keep the optional wire collections independent for compatibility. Reuse one order, deduplication, size and scroll retention policy. The UI combines both with tools into chronological gaps using the existing turn-aware ordering. Distinguish tool and turn outcomes and keep ordinary successful turns quiet. Collapse bursts without hiding a failure. No synthetic messages.
3. Move chat preference propagation into the panel owner. A visibility change cannot alter history reads, terminal control, limits or task inspection. Older clients ignore the optional field. Older hosts and new event types leave no invented record.

## Risks / Trade-offs

- A provider may only record a permission decision at tool completion. Date the record with the result and explain that association. A stale snapshot cannot reconstruct an approval interval.
- Old rows can disappear while reading. Retain dated events only within kept message ranges of the same conversation. Drop optional data before reducing essential history on crowded connections.

## Architecture impact

Update descriptions of agent_api, agent_host and gpui_workspace and the Agent session view section in docs/architecture.md. Existing component relationships cover transport, settings and rendering.

## Provisional decisions

- **SCE-1** (2026-12-31, provisional, tbd) Enable additional chat events by default with a separate opt-out. A single visibility preference could hide subagent results when only other events are unwelcome.
