# Design

## Context

The installed CLI follows the local or host backend, including the WSL payload. It already prints the versioned guide before discovery. The desktop uses the bundled adapters to read conversations. Its composer writes to its own terminal. A separate command for deliberate contact between tools can use the native messaging adapters without changing either path.

## Goals / Non-Goals

Keep one installable binary and one current Splitty guide. Make skill export and messaging help offline. Preserve ordinary job grants, provider policies and the distinction between an attempted send and a response. Avoid implicit startup, prompt injection, shell setup, dashboards and general access to transcripts through this command.

## Decisions

- The CLI calls the bundled library in its own process with native sender detection. Only the help text and offline guides are available under a job grant. No privileged lookup or desktop stream is involved. Keep the existing private per-sender rate limit and v1 envelope. The messaging guide explains how to prefix a standalone reply example with `splitty`.
- Use the library's exact lookup for the CLI, including waits. A session with a similar name must never take over a missing address. Session selection, inbox checks and transport uncertainty stay with the adapters. Keep the original CLI's text receipts and structured operation results so that chat can apply its existing checks.
- Recognize one optional literal `splitty` program before the exact `agentctl` subcommand. Continue to reject examples, pipelines and shell expansion. Keep receipt checks and message inspection passive.
- Print a short skill that defers to the installed CLI. Each invocation gets its host's current instructions, even if a copied skill outlives the old CLI.

## Architecture impact

Update descriptions of `server.main`, `server.cli` in `architecture/server.c4` and `gpui.gpui_workspace` in `architecture/gpui.c4`. Update CLI Flow and Agent Session View in `docs/architecture.md`. The external library is already vendored. No new workspace component, relationship between components or Splitty wire operation.

## Risks / Trade-offs

A provider may lack an inbox, require approval or time out after submission. Preserve the error and do not retry. A peer message conveys no authority. The native sender can be unknown. Never infer it from the workspace. Older Splitty builds lack the new commands and can still read standard envelopes. Older chat views may display a generic shell step. No migration or protocol negotiation is required.

## Provisional decisions

- BA-1 (provisional, tbd) 2026-12-31. Ship the messaging subset under `splitty agentctl`, with full addresses and no session resume. A second binary would have to follow each desktop and host package and could shadow an independent installation.
- BA-2 (provisional, tbd) 2026-12-31. Export the skill on stdout. Automatic installation would require choosing providers and handling existing local instructions.
