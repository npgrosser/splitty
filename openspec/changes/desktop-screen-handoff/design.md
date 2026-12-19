# Design

## Context

The [lifetime experiment](../../../docs/desktop-handoff-spike.md) exercised the shared runtime using a simulated retention command. The new path uses the production owner protocol and an independent daemon.

## Goals / Non-Goals

Preserve a running Screen across launcher loss and return, without a required daemon on desktop startup. Leave ordinary embedded sessions, general daemon restore and private desktop discovery unchanged. Do not mix independent helpers in a single desktop workspace in this increment.

## Decisions

Launch a detached private helper with a transient foreground relay. The helper owns the mux, control socket, PTYs and terminal parsers until final shutdown. The daemon brokers a distinct, same-account namespace of live references. A helper serializes the lifetime decision with launcher loss and reattachment. A daemon reconnect queries the live helper. Never store handed shells as spawnable entries in daemon state. An existing desktop is still a view while a Screen is retained. Only one owner carrier may be present.

Use exact helper and Screen identities. Bind and connect through verified private sockets. Prevent a scoped job from managing the handoff. Limit terminal access to the named retained session. The original controller never changes, so an input queue cannot race a keeper takeover. Avoid replaying client writes after disconnection.

The local Screen menu reads retention status from the helper without starting a daemon. Only the local main connection may request an update. The helper supplies the instance and verifies the revision and a session from the selected Screen at the decision point. Both CLI and UI use the same broker decision. On Windows the installer offers a separate Handoff shortcut, preserving the default launch.

Transient listener failures delay acceptance and leave the owner, active connections and existing terminals running. The retry deadline survives other work in the event loop.

## Risks / Trade-offs

A helper crash affects all its Screens. Old helpers must stay executable across updates. A full distribution shutdown still ends its processes. This design retains the trusted same-account boundary and does not provide isolation against arbitrary code running as that user.

## Migration Plan

Ship the path as an opt-in. Test transfer, loss of a reply, independent daemon restart, explicit resume and final shutdown with disposable configurations. Returning every Screen before a downgrade avoids depending on a newer broker.

## Architecture impact

Extend native and main in architecture/server.c4 with the detached launcher and broker. Route launch selection through the existing desktop startup and owned service in architecture/gpui.c4 and architecture/client-core.c4. Update Server Modes in docs/architecture.md. No change to the ordinary daemon workspace format.

## Provisional decisions

- DSH-1 (2026-12-19, provisional, tbd) Make the initial integration opt-in and resume an existing helper in a dedicated desktop instance. The alternative is to combine multiple backends inside an open window.
