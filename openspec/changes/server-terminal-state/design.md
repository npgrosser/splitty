# Design

## Context

The PTY reader records bytes under a session lock. A separate size watcher can skip intermediate sizes. A retained window keeps parsing output while hidden. The client cannot repair missed cursor movements from a later size alone.

## Goals / Non-Goals

Provide one order at the session boundary and recover native views from server state. Keep native input handling, legacy streams, job logs and direct CLI attaches compatible. A PTY cannot label the size a program assumed while writing bytes already queued in the kernel.

## Decisions

1. Serialize output, applied sizes and checkpoint insertion under the session output lock. A negotiated keeper acknowledges the resize among output records. A local resize uses the capture lock around the actual call. This establishes the order seen by the server and its readers. A watch channel can still carry policy metadata. Every opted-in stream gets its own bounded queue.
2. Maintain a headless parser per session. A snapshot encodes terminal state as VT for a fresh emulator. Preserve continuation across split writes and decline unsafe snapshots. Retain the old ring as a fallback and for jobs. Adopting a keeper can reconstruct only what it retained.
3. Negotiate with `terminal-state-v1` and `attach.terminalState`. Frame a snapshot with `terminal.snapshot` and `terminal.ready` for the same session and revision. The ordered queue places a resync between complete output records. Only the requesting stream receives the replacement. The client can swap a staged view at completion and continue processing live bytes. Existing connection delivery closes on overflow, so recovery after a gap uses a new attachment.
4. Trigger recovery on return to a changed background view. Keep the PTY and other viewers independent. Suppress replay replies and clipboard effects. Keep the existing redraw request for legacy attachments.

## Architecture impact

In architecture/core.c4 the pty component owns virtual terminal state and feeds protocol through its existing session interface. Keeper confirms resizes. The server client_session codec carries the opt-in. The client connection, native_workspace and GPUI workspace/terminal handle recovery. Update the session protocol, PTY capture, keepers and native display sections of docs/architecture.md and wire shapes in docs/protocol.ts.

## Risks / Trade-offs

- The service uses `avt` 0.21.0 with a VT serializer adapted for Ghostty. The two emulators can disagree about grapheme widths and reflow. OSC 8 links retain their text only. The serializer preserves the base glyph and the cursor column for text and emoji variation selectors (VS15 and VS16). The presentation may differ after restoration. Shell marks, custom palette changes and image data are outside the text snapshot. Decline unsafe states such as visible combining marks, graphics and incomplete strings. An unsupported attach receives byte replay and can request the legacy redraw.
- Each session, including managed jobs, keeps at most 1024 rows of history. Encode history before the screen, up to 2 MiB within a 4 MiB transfer. A restored view can have less scrollback than an uninterrupted local view. Preserve local interaction by skipping a replacement while scrolled back, selecting, dragging or searching. The raw ring and job log cursors remain independent.
- Older keepers have no resize acknowledgement. Ownership transfer returns the current size where supported. Earlier sizes cannot be reconstructed from a ring of output. Missing bytes on adoption or reconnect disable further snapshots for that session. Extreme dimensions, expansion and reflow also fall back to the raw path.

## Follow-up questions

The [terminal sessions backlog](../../../docs/issues/openspec-baseline-findings.md#terminal-sessions) tracks the keeper resize timeout and saved autowrap findings.

Evaluate persisting a checkpoint in keepers, the trade-off between history depth and latency, and preserving hyperlinks, shell marks, graphics and palette changes. The proposed `capture-pane` CLI and control API need access checks for owned jobs, a history limit and decisions about remote routing and waiting for text. These reads should be independent of attachment and size policy.

## Migration Plan

Deploy in either order. The server advertises the capability. Old clients omit the opt-in, old services receive legacy requests. Removing the opt-in returns to byte replay.

## Provisional decisions

- STS-1 (2026-12-18, provisional, tbd) Use a portable Rust server emulator and negotiated VT snapshots with live bytes. Cell-diff transport and server builds linked to the desktop library would require additional deployment work.
