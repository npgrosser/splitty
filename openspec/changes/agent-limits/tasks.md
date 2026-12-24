## 1. Check the sources that were not measured

Each check is one query. Record time, processor time, memory and the names of the fields in the design, never a value that names an account.

- [x] 1.1 Codex: `account/rateLimits/read` without parameters over the socket of a running service, on a connection opened like that of the adapter. 2026-12-24, Codex 0.179.0, a private service: connection ready after 0.05 s, answer after 0.8 s. `rateLimits` and `rateLimitsByLimitId.codex` with `limitId`, `limitName`, `planType`, `primary` (`usedPercent`, `windowDurationMins`, `resetsAt`) and an empty `secondary`. Beside them stand `accountId`, `credits` and others that the adapter does not read.
- [x] 1.2 Antigravity: `agy --no-server usage --json`, with `agy server status` before and after. 2026-12-24, Antigravity 1.6.4: 3.1 s, 3.8 s of processor time, 323 MB, one line of JSON, no server before or after, no process and no file left. `command.data.groups[]` with `name` and `buckets[]` (`id`, `window`, `remaining_fraction`, `reset_time`), as in the design.

## 2. Adapters (`vendor/agentctl`)

- [x] 2.1 `NativeLimits` (plan, windows) and `NativeWindow` (scope, minutes, used, resets, time) in `backend.rs`, with `Backend::reports_limits` (default no) and `Backend::limits` (default unsupported). `NativeContext` gets the recorded limits. The fake adapter gets settable limits, a hold and a count of queries, and a settable context.
- [x] 2.2 One helper that runs a CLI for one question as the design describes: environment, working directory, own process group, bounded output, the order in which it ends a process, the wait for it, and a guard that ends the group when the query is dropped. The limit of 15 s is a field of the adapter options, so tests can shorten it.
- [x] 2.3 Claude Code: the query, the reading of rows with the fallback to `five_hour` and `seven_day`, and the known beginning of the session ID. Leave such sessions out of the entries before a name is looked up, and out of the output of `claude agents --json`.
- [x] 2.4 Codex: the call over a connection of its own, the method in the read-only list, and `rate_limits` from `token_count` in `rollout_context`. A new `turn_context` does not reset them.
- [x] 2.5 Antigravity: `AgyOptions` gets the executable (`AGENTCTL_AGY_BIN`), then the query and the reading of groups. The text "Never starts `agy`" gets its exception.
- [x] 2.6 In-process (`crates/splitty-agent/src/host/tests.rs`, stand-in programs in a temporary directory, so that the workspace checks run them):
  - Claude Code answers after other lines: rows of a session, a week, one model, an unknown group for all models and a scope of an unknown kind; an older answer without rows; an account without limits; `rate_limits: null`. An account identifier and an amount in the answer are not in the result.
  - An address, an identifier as a whole and in part, a character that turns text around and 41 characters, each in place of the plan, the model, the surface and the group: none is in the result, and neither are their windows. The names that the CLIs use pass.
  - The program receives the arguments, the question and the environment of the design, and no `CLAUDE_CONFIG_DIR` for the default directory.
  - A silent program with a child: both are gone after the shortened limit, and the next query brings an answer. The same for a program that ignores SIGTERM, and for one that prints without end.
  - A host that ends in the middle of a query: the program and its child are gone, and with them all work of the hub.
  - 4 MiB of errors before the answer do not hold it up. Of 3,000 windows 16 are read, a very long name before 40,000 windows costs no time, and an answer over the limit is a failure.
  - While the entry of a query stands among Claude's sessions, neither the listing nor the output of the listing command shows it, and no listing command is started for its name.
  - Antigravity: two windows of one group, a second group, a `3p-` bucket, no quota.
- [x] 2.7 Unit (`codex.rs`, extend `rollout_context_verifies_identity_and_ignores_partial_or_previous_turn_usage`): recorded limits with their time, two limits in one file, a turn without a record, `rate_limits: null`, a record of another plan, and after it one dated ahead of the clock. In-process with the fake socket of the same file: the call, an error of the service, one attempt only, an address as name, ID and plan, 20 limits. The workspace checks do not run the tests of this library. Run them in a temporary copy of `vendor/agentctl` (`cargo test -p libagentctl --features test-util`), so that no lock file is left in the repository.
- [x] 2.8 `vendor/agentctl/README.md`: add the extension to the list.

## 3. Host (`crates/splitty-agent`)

- [x] 3.1 `lib.rs`: `Limits`, `LimitWindow`, `LimitsProblem`, `Frame::limits` and `Request::Limits(bool)`, with the ability described like `pictures`.
- [x] 3.2 `host/limits.rs`: the state per provider, the rule for asking, the last answer and the newest record, the projection into a frame with its bounds. A query that ends without a result counts as a failure and frees the slot.
- [x] 3.3 `host.rs`: find `agy` like the other CLIs, project the limits before the early frame, hand recorded limits over in `history`, serve `Request::Limits` for the session on display.
- [x] 3.4 Unit (`host/limits.rs`, given times):
  - Due: without numbers, at 4:59 and 5:00 minutes, after a failure and after "no limits", after a reset, with one old and one fresh limit. A refresh is always due, except while a query runs.
  - Times: a record ahead of the clock, also by the largest number, changes nothing and does not hide a failure. A clock that is set back.
  - Sources: a newer record replaces the previous one as a whole and its own limits of the answer, an older one nothing. An answer replaces everything. Another plan deletes the answer for good, also when the next record names no plan, and makes one query due, or another one if a query runs at that moment.
  - A panic over one provider leaves the others usable.
  - Projection: a window after its reset, one without a reset after its length, one of unknown length, the oldest time, 17 windows.
  - Encoding: a frame without the field, unknown problems, missing fields.
- [x] 3.5 In-process (`host/tests.rs`, panels with the fake adapter):
  - Two panels ask together: one query, both frames show running and then the result.
  - A panel that never asks starts no query. A refresh during a query starts none.
  - A failure after a success keeps the numbers. A query that ends without a result frees the slot.
  - A frame without a selected session has no limits, also while a CLI is in the foreground that the host has no record of.
  - A likely conversation has none either, with older desktops too, and a request there starts no query (`a_guess_authorizes_nothing_and_a_choice_outweighs_it`). One that the user has chosen or that the terminal names has them.
  - Recorded limits appear without a query and keep `Limits(false)` from starting one, until a record names another plan.

## 4. Way to other machines

- [x] 4.1 `bridge.rs` and `bridge/server.rs`: `Input::Limits(bool)`, not essential, so a busy panel drops it.
- [x] 4.2 `crates/splitty-server/src/host/bridge/agents.rs`: admit `Limits` for an attached panel.
- [x] 4.3 In-process (`bridge/server.rs`, extend `panel_and_index_share_one_stream_and_close_independently`): both values cross, the limits of a frame cross, repeated requests to a busy panel leave the stream and its essential requests intact. Two hubs with different limits stay apart (a host each for the local machine and SSH).
- [x] 4.4 Smoke (`crates/splitty-server/tests/daemon_lifecycle.rs`, extend `probe_remote_agent`): the bridge stays open after `Limits` on an attached panel. The existing test runs the real bridge in a home of its own. In-process, the bridge would start the host against the home of the user. A second connection ends while the CLI hangs in a query, and the CLI and its child are gone. The same for the helper behind the WSL pipe (`tests/native_endpoint.rs`, extend `agent_helper_finds_user_local_clis_and_follows_the_first_transcript`). Only a process that ends can show this.
- [x] 4.5 `docs/protocol.ts`: `Limits` in `HostAgentControl`, the form of the field in the text about frames, and the missing `Shell` request and answer.

## 5. Setting

- [x] 5.1 `agents.showLimits` in `splitty-core` (`AgentSettings`, on by default), `splitty-client-core` (`SettingsField` with every match, the appearance snapshot) and the Agents section of the settings page.
- [x] 5.2 Unit (`config/settings.rs`, extend `test_agent_settings_roundtrip`): the default for an older file, a stored change. In-process (`local_service/zoom_tests/settings_tests.rs`): the new field in `edit()`.

## 6. Desktop (`crates/splitty-gpui`)

- [x] 6.1 `workspace/agent/chat/limits.rs`: the wish to ask, the shares at the composer, the details, also inside Activity when the composer shows none. Share color and bar with the context size.
- [x] 6.2 The hooks listed in the design, and nothing else in the files that other changes to the chat touch.
- [x] 6.3 Unit (`chat/limits.rs`): two windows for all models, the limit of one model at 74 and 75 % with its name, one window in a narrow pane, equal shares, the texts for lengths, the colors at 74, 75, 89 and 90 %. The wish: into sight, out of sight before it was sent, the end of a turn, a question in the middle of a turn, another provider.
- [x] 6.4 In-process (`chat/limits.rs`, view tests with the fixtures of `workspace/command_tests.rs`):
  - A chat opened in an active window asks once when the first frame with limits arrives, and not again while it stays there.
  - The end of a turn asks in sight. In an inactive window and in a hidden chat it asks only after the return. The return to the window asks without a turn too.
  - Several updates without a turn and any amount of time send nothing.
  - A click opens the details, **Refresh** sends `Limits(true)` once and rests while a query runs.
  - No limits and a failure show nothing at the composer and a line in Activity. A failure after numbers keeps them.
  - A frame without the field (an older host): no request, no display.
  - The setting off, and settings that have not arrived: no request, no display. Turning it on asks.

## 7. Documentation and trial

- [x] 7.1 `docs/agent-sessions.md`: the display and its details, when Splitty asks and what a query is, the setting, and under "Limits" agents with credentials of their own in the terminal. `docs/architecture.md`, "Agent session view". `architecture/agent.c4`: the description of `agent_host`.
- [x] 7.2 `openspec/open-decisions.md`: AL-1 to AL-6 as they are after the build.
- [x] 7.3 Trial with the real CLIs in the real window, recorded here: the numbers agree with `/usage` and `/status`, Claude's processes are gone after a query, the overview does not flicker, a remote Linux host. On a Mac: whether the query brings up a Keychain dialog. Name what could not be tried.
  - On Windows with a release build and the CLIs in WSL, 2026-12-24, signed in with subscriptions: Claude Code 2.1.358, Codex 0.179.0, Antigravity 1.6.4. Shares and reset times agree with `/usage`, `/status` and `/usage`. Claude Code itself named no session limit at that time, so the chat shows none either.
  - The shares of Claude Code are there with the chat, and its process is gone after 0.3 to 0.4 s. The overview of agents does not change meanwhile. Codex and Antigravity show them after the first reply, when the conversation is known.
  - On Linux with a stand-in CLI: a host behind SSH shows its own numbers beside those of this computer. Eight changes between both chats start no query, **Refresh** starts one. Colors in a dark and a light theme, the limit of a single model, a narrow pane, the setting off and on.
  - Quitting the app during a slow query ends the query at once, on Linux and on Windows.
  - Not tried: a Mac, so also whether a Keychain dialog appears, and a CLI that is signed in with an API key.

## 8. Completion

- [x] 8.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - **Scope:** the whole change at `acfefa58`, based on `dcfc6490`. After two rebases, which brought only the release of a version, the same state is `9d291f0d`.
  - **Reviewer:** a model of a different family than the builder, without part in the work, read-only.
  - **Probes:** (a) End a process that has started a helper, first alone and then as a group. Expected: nothing stays when a query is cut off. Observed: the helper outlives the process and ends only with the group. (b) Write 512 KiB to an error output that nobody reads, then the answer. Expected: the answer. Observed: it waits until the time limit. (c) The existing test of a guessed conversation confirms that the host selects one. The 16 focused tests passed.
  - **Result:** changes required, eight findings. 1, 2, 4, 5 and 8 were then reproduced by tests that failed before the fix. The tests for 3 and 7 fail when the fix is taken back.
  - **Decisions:**
    1. *What a CLI has started outlives a host that ends.* Fix now. A guard ends the process group when a query is dropped. The guard alone was not enough: a real SSH bridge in three of four runs, and a real WSL helper in four of five, exited before the agent host had dropped anything. So each host process now waits for it. A crash or a signal stays accepted and is named in the design.
    2. *Names from a CLI can carry account data or characters that turn text around.* Fix now, by one filter in the adapter.
    3. *A malformed time can overflow, defeat the pause between queries and block every provider.* Fix now. Records ahead of the clock do not count, the arithmetic is bounded, and a panic leaves the store usable.
    4. *A guessed conversation shows the default account.* Fix now. Limits belong only to a conversation that is verified or chosen.
    5. *Output of a CLI can stall the host.* Fix now. Errors are read at the same time, 256 KB are looked at, and the number of windows is bounded before any work on text.
    6. *Claude Code's own list shows a query for about a second.* Accepted. The CLI offers no documented way around it. The user guide now says so.
    7. *Old numbers stay after a change of the account.* Fix now what lasts: numbers of another plan go at once, and an answer or a record replaces its predecessor as a whole. The return to the window already was an occasion to ask and now has a test. There is still no timer, so a chat that is left open and untouched can keep old numbers until their windows reset. The design had promised five minutes and is corrected.
    8. *A limit for all models counts as that of a single one.* Fix now. Only a window that names a model or a group has a scope.
  - The claim of 2.6 that a query works after a failure is now part of its test.
  - **Recheck of 1 to 5, 7 and 8** at `d2317084` (now `39a92434`) by the same reviewer. The 21 targeted tests passed.
    - **Probes:** (a) The real helper with a stand-in CLI that states a synthetic UUID as its plan and as a model. Expected: neither crosses the pipe. Observed: both did. (b) The state of the host in a program of its own: an answer for Pro with 5 and 92 %, a record for Plus with 2 %, a record without a plan with 3 %. Expected: only the 3 %, and a query is due. Observed: 92 and 3 % as Pro, and no query due. (c) The same with one session that holds a valid record for Plus and after it one dated `i64::MAX`. Expected: Plus. Observed: the old answer. (d) The real helper with a CLI that ignores SIGTERM. The end of the input removed both processes, SIGKILL left both. (e) The comparison of names with two threads of the same title in different projects, and with a shortened title. Both matched.
    - **Result:** 5 and 8 are done. Each of the others leaves one finding, listed here under its first number.
    - **Decisions:**
      - *1. A query can outlive a host that is killed, or a bridge that a broken control has switched off just before the connection closes.* Accepted. The CLI prints and ends by itself within seconds. The design names it under the failure modes, together with an app whose host needs longer than the time that is left when it quits.
      - *2. An identifier passes the filter for names.* Fix now. A name with eight or more hexadecimal digits in a row, one of them a decimal digit, is dropped too.
      - *3. A record ahead of the clock removes a valid one before the host can reject it.* Fix now. The adapter leaves it out before it puts the records together.
      - *4. A thread of another account with the same name shows the default account.* Accepted. The limits follow the conversation that the chat shows, and which one that is belongs to another part. The design says so.
      - *7. Numbers of a previous plan return with a record that names no plan.* Fix now. Another plan deletes everything that is stored under the old one, the last answer included, and a query is due.
    - Each fix has a test that failed before it. With these decisions the review is closed.
- [x] 8.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
  - 2026-12-25: 2227 tests of the workspace and 536 of the window with `ui-test-support` pass, clippy and the format are clean, 24 specs valid.
