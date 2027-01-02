# Splitty backlog and OpenSpec baseline findings

This backlog began with the October 2026 baseline review. It also tracks deferred findings from
later changes. Read the relevant area before starting work. Follow [Working together](../working-together.md#backlog)
when recording a finding. Keep bugs out of the behavior guarantees in `openspec/specs/`.

Line numbers in the original findings refer to the tree at commit `b495e1c`.

## Bugs and gaps

- **Resolved on 2026-12-30. Replayed live Codex text could appear below newer records.**
  After `smooth-agent-chat`, a repeat of the same item on resume could reset its
  time and put the answer back below 100 newer entries in the same turn.
  `a_chat_can_miss_the_record_of_a_live_codex_answer_while_at_rest` now replays
  the old ID and then sends a new one with the same words. Only the new one appears.
  `a_rejoined_codex_stream_advances_only_when_the_answer_changes` covers partial
  repeats, a missing beginning and genuine changes.
  `each_codex_item_reconciles_its_own_text_on_rejoin` checks two items on one
  resumed stream for duplicate or missing words. The tests simulate the replay.

- **Two apps on one computer overwrite each other's saved forwards** (2027-01-01, seen in the code during
  `reach-desktop-screens`). Each service reads `remote-forwards.json` and `remote-reverse-forwards.json` when it
  starts, and writes the whole file from memory with every change. With two apps open, a rule that one has saved is
  gone after the other one has saved something. To see it, save a forward in each and restart both. The port names
  (`port-catalog.json`) are read again before each change; the same would do here. Two changes in the same moment
  still lose one, of the port names and of `config.toml` as well, since no lock spans the processes.

- **A daemon restart forgets a status that lies more than a megabyte of output back** (2027-01-01,
  `wait-for-jobs`). The new daemon has no record of its own and reads the status again from the output
  that the keeper holds. A program that reports `done`, prints more than that without another report and
  then sees a restart has no status any more, so `splitty wait` waits for its next report. Agents print
  little after `done`, and one at work reports its next status anyway. The title has the same limit. To
  see it, let a job report `done`, print 1.3 MB and sleep, restart the daemon and wait for the job. A
  remedy would keep the last status beside the session, as the registration of Codex is kept.
- **A query for the commands of Claude Code can start in a folder that was just replaced** (2027-01-02,
  `agent-command-lists`). The host looks for the folder of the conversation right before it starts the process,
  but by its path (`Store::ask` in `crates/splitty-agent/src/host/commands.rs`). Replaced in the instant between,
  the new folder's settings are loaded. That takes write access to the parent folder as the same user. To rule it
  out, start the process from an open handle of the folder. Check with a replacement right after the look.
- **Most commands of Codex act on the pane that started its service** (2027-01-01, `wait-for-jobs`).
  Codex runs the commands of all its terminals in one background service, with the environment of the
  terminal that started it. `split`, `open`, `review`, `comments`, `download` and the other commands
  with a default pane therefore act beside that pane, or fail once it is gone. `SPLITTY_SOCK` comes
  from there too and can name a server that has ended. Start Codex in one pane, then in another, and
  let the second one run `splitty split`. `splitty run` already looks for the pane that shows the
  calling conversation (`place` in `crates/splitty-server/src/cli/jobs/agents.rs`).

- **HTML resources by rare names** (2026-12-29, `trusted-html-images`, `trust-html-documents`; narrowed
  2027-01-01 by `serve-html-resources`). Numeric entities and `&amp;`, `&lt;`, `&gt;`, `&quot;` and
  `&apos;` in a filename are resolved, and a file that is used several times is held once. Other
  named entities are not: `<img src="caf&eacute;.png">` is listed as missing beside an existing
  `café.png`. Written as UTF-8 the name works.

- **A running document that changes its folder in the address misses its files after an edit**
  (2027-01-01, `serve-html-resources`). A script calls `history.pushState(null, '', '/chapter/2')`, then the
  file changes: the new version is loaded at `/chapter/2` and resolves `x.js` to `/chapter/x.js`, which
  is refused. Running it again helps. Check with that order of steps in `tests/web_view.rs`.

- **A start on an overloaded Windows machine can end at "native handshake timed out"** (2026-12-24, seen
  once). The window then shows "Splitty could not start" and "Starting the backend in 'Ubuntu'". Memory and
  swap were full and the load was 47 on 16 cores; WSL's own bridge had timed out shortly before. 50 watched
  starts at a load of 20 to 28 had no failure. The handshake has five seconds
  (`HANDSHAKE_TIMEOUT` in `crates/splitty-transport/src/wire.rs`).
  On 2026-12-31 (`keep-tool-decisions-in-tools`), two of five Windows workspace smoke runs
  timed out before the first pane. Three passed all 22 stages. A separate call through
  `wsl.exe` to print the backend version returned `Wsl/Service/WSAETIMEDOUT` after 58 seconds
  between two successes under one second. Compare the time to start a trivial WSL command
  with the time to the first backend frame under load and at idle.

- **Ctrl+C during a flood of output shows late on a slow link** (2026-12-24,
  `slow-viewer-catches-up`). At 1 MB/s the prompt appears after about 5 s: up to 2 MiB are on their way
  (`ROOM_BYTES` in `crates/splitty-transport/src/queue.rs`), and up to 4 MB wait in the queue of the
  viewer. Everything else on the connection waits for the first part as well. Two remedies: let less be on
  its way where receipts come late, and give a viewer that interrupts a program the current state at once
  instead of its queue. The second leaves out scrollback.

- **An owned service can end with status 1 on a busy machine** (2026-12-24,
  `start-opens-take-turns`). `rust_embedded_owner_shares_runtime_across_reload_and_reaps_its_jobs`
  then reports "The helper process stopped (exit status: 1)" when the owner
  closes. With every processor busy it failed in 1 of 12 runs, and before
  that change in 1 of 36. The reason is not known; the helper's own message is lost.

- **A touchpad on X11 steps through several tabs in one swipe** (2026-12-24,
  `one-tab-per-swipe`, read in the code and tried with made-up events, not with
  a touchpad). The X11 client in `vendor/gpui_platform_linux` reports smooth
  scrolling as fractions of lines, and over tabs each line event is a step of a
  mouse wheel. Adding the fractions up to a whole line would tell them apart.
  Such an event also leaves no trace of its step: the rest of the swipe scrolls a
  long list of Screens once the pointer is over the Drawer (`drawer-list-scrolls`).

- **A message can go out twice in one over a slow connection** (2026-12-23,
  `agent-chat-follows-terminal`, reduced by `calm-remote-reconnect` and `smooth-agent-chat` on 2026-12-29).
  A late cursor move in front of an identical draft passed for the first echo, turning `go` into `gogo`.
  The desktop now waits before writing if the old draft can supply the first echo, including a folded paste.
  `a_slow_cursor_does_not_confirm_a_second_copy_of_the_draft` exercises two delays on one connection.
  Across a connection loss, old input can still arrive after the check of an empty line. Hold back the bytes
  of the first attempt until just after the second one begins and check what reaches the PTY. See also
  “What was typed over a lost connection can still arrive” below.
- **A window that loses its stream to the service of its own machine ends that service** (2026-12-24,
  `calm-remote-reconnect`, read in the code). The stream can end while the service is alive, for example over a
  full queue or a frame that cannot be read. `crates/splitty-client-core/src/native_workspace.rs` then stops with
  "Local connection closed", and `finish_owned_run` closes the service with every Screen that is not kept. Open a
  new stream to the service instead and keep the picture meanwhile, as for a host that returns. Check with a test
  in the process that ends only the stream.
- **Fixed (2026-12-26, `restart-after-service-loss`): a window offered no way on after the end of the service of
  its own machine.** It now says so over its content and starts the application again after a click. What ran in
  terminals that were not kept is gone, which `workspace-restore` is about.
- **Resolved in `smooth-agent-chat` on 2026-12-29. A second Enter could accept a choice in a slow picker.** The
  desktop sends one Enter for commands too. The view test
  `a_command_does_not_send_another_enter_to_a_slow_terminal` holds the CLI after it receives the first one.
- **Deep reads can reach the history limit** (2026-12-29, `smooth-agent-chat`). Codex and Claude
  read from the end to find a page. An anchor more than 30,000 Codex items back or a read taking
  over 20 seconds can leave older text out of reach. Measure repeated requests near that boundary
  against a long turn and a compacted transcript. Check any reusable cursor against changes of file,
  session, retained records and service connection.
- **Unframed Claude editors with custom status lines can still need manual recovery** (2026-12-29,
  `smooth-agent-chat`). A redraw with blank rules, a custom model label and no recognizable mode footer
  can leave the line unrecognized. Reading and drafting remain available. Record a clean terminal trace
  with that setup and compare it with a picker and a shell before widening the fallback in
  `workspace/agent/prompt.rs`.
- **What was typed over a lost connection can still arrive** (2026-12-25, `calm-remote-reconnect`, read in
  the code). When the network is back, the system can deliver what an `ssh` that has ended had not sent yet,
  after the next connection is there. The service takes it as any input. In a chat it leaves a text in the
  input line that nobody has asked for, and in a shell a command without its Enter, or with it. Let a window
  name itself, so that its service drops what comes over an older connection of the same window. Check with a
  network that is blocked for 20 s while somebody types.

- **Fixed: the OSC 52 write toggle was not persisted.** The frontend exposed
  `terminal.allowOsc52Write`, but the server settings struct discarded it on PATCH.
  The server now stores and returns the field, with an enabled default and a durable opt-out.

- **Fixed (2026-11-14): a port forward whose `ssh` failed could lose the reason.** A forward or a shared
  port reads `ssh`'s output for its ready line and, when the output ends, read `ssh`'s status once
  (`crates/splitty-remote/src/tunnel/forward.rs`, `tunnel/reverse.rs`). The output of a process ends as it
  exits, a moment before its status can be read, so a refused login or host key was at times reported as
  "ssh ended before the relay reported" (or "SSH ended without confirming its local forward") without `ssh`'s
  own diagnostic and hint. Seen as a failure of `failed_setup_preserves_ssh_diagnostics_after_cleanup` in
  the release run of v0.4.2. Both now wait up to two seconds for the status after the output ended; the
  tests run an `ssh` that closes its output before it exits.

- **Fixed: terminal replies typed into the shell on resume.** Historical output contained OSC color
  queries (notably OSC 11), which the emulator answered again after the querying program had exited.
  The attach router now strips historical terminal report requests before rendering, across frame
  boundaries. Output after `attached` remains live, including while the view is still being wired.
  Both renderers use this path; existing host daemons need no update.
- **Fixed in `compare-with-branch`: comparisons failed in a repository with a split index**
  (`core.splitIndex`). The private copy of the index lacked the `sharedindex.*` file it refers to. Git's
  private directory now gets a copy of that file, not a link: Git renews its time when it reads the index.

### workspace-model

- **Fixed in `mux-layout-consistency` (2026-11-07): split sizes used the wrong child count.**
  Explicit sizes now match the same-axis parent's resulting child count, or the two-child wrapper
  for a different axis/root slot. Invalid counts and non-finite sizes reject without mutating state
  or producing session effects.
- **Fixed: `move_pane` lost panes.** With `direction` but no `targetSplitId`, an unknown or non-slot `targetSlotId`,
  or a target the move itself removed, the pane dropped out of the layout while the op reported success; moving the
  only pane of a parentless root slot duplicated it. Since `arrange-panes` (2026-10-30) all of these are rejected
  and leave the layout unchanged.
- **A partial `reorder_screens` hides screens.** Screens missing from the list leave the screen order but stay in
  the workspace, so they vanish from `mux.welcome` and listings (`mux/reducer.rs:136-143`, `mux/store.rs:96-108`).
- **Missing validation:** `resultingSizes` on close/move, `sourceResultingSizes` and float bounds are unchecked.
- **A new tab or split off a floating pane is rejected.** `split_pane` needs its pane in the root layout
  (`mux/validate.rs`, `validate_split_pane`), but the client offers new tabs and splits in floating groups. After the
  `mux.op_failed` the client spawns the session itself, so the pane is unknown to the server: gone after a reload
  while its shell keeps running, and every op on it fails. Found on 2026-10-12 while verifying
  `connection-scoped-frontend`; before that change the group header's buttons sent no op at all.
- **Ordinary session status never leaves `starting` in the model** (managed jobs added by `cli-control` do track their lifecycle), and ordinary pane title/cwd/role are never updated after
  creation. The daemon's respawn check for exited sessions (`daemon/mod.rs:108`) therefore never sees live data.
- **Fixed in `remove-protocol-leftovers` (2026-11-13): the pane role `webview` existed in the model, but no op
  created it.** A restored `state.json` closes such panes; a window reads the role from an older host as `terminal`.
- A job pane placed as a tab does not become its slot's active pane, unlike `new_tab` and `open_viewer` with `tab`
  (found on 2026-11-06).

### mux-protocol

- **Fixed in `mux-layout-consistency` (2026-11-07): layout-only mutations were not consistently announced.**
  Notifications now follow the changed screen IDs rather than process effects or an operation allowlist,
  with actual added/removed IDs and successful spawn events before one nudge per affected screen.
  The documented window-local `select_tab` exception remains silent.
- **Fixed in `mux-layout-consistency` (2026-11-07): parsed rejected ops were reported selectively.**
  Every parsed dispatch rejection except `select_tab` now reaches its originating client, whose
  frontend resyncs the named screen. Existing malformed/unknown-message policy remains unchanged.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Workspace directory reconciliation was incomplete between web windows.** Screenless nudges
  now announce order/activation changes, but the web client ignores them. A nudge naming a removed
  screen requests a snapshot that the server intentionally does not send. A directory snapshot/event
  and connection-local reconciliation are separate follow-up work; notification delivery alone does
  not make screen order/removal converge across windows.
- **Resolved: failed spawns no longer announce a nonexistent session.** Only successful
  spawns produce `mux.pane_spawned`; a failed spawn reports `mux.op_failed` to its origin.
  Accepted model changes still notify peers, including when their process effects fail.
- **Stale paths checked (2026-11-15, `remove-browser-access`):** the old `ws/sender.rs`,
  `ws/handler.rs` and `ws/mod.rs` findings describe an obsolete implementation. The retained
  `client_session` and native transport use bounded delivery and ordered welcome/batches;
  removing the gateway does not remove those guarantees.
- `mux.welcome` does not include the active screen.
- **Unknown session message types end the native connection** (RWS-6).
  Transport validation closes the connection before dispatch. The Malformed and
  Unknown Messages requirement calls for an `error` event and an open connection.

### control-api

- **Fixed in `cli-control`: generated screen IDs and spawn results.** HTTP creation returns the actual screen ID, revision and successful pane/session mappings; nudges use that ID. Failed starts return errors and never emit successful spawn events.
- **`home.update` does not validate the shell profiles in a `shells` patch.**
  The update path accepts the settings object without applying shell profile
  validation.
- Panes get `SPLITTY_SOCK` even when the socket could not be created (`main.rs:391-394`).
- **`terminal.allowOsc52Write` is never saved** (found on 2026-10-13 while adding `remote.autoForwardPorts`).
  The server's settings have no such field (`config/settings.rs`, `TerminalSettings`), so `PATCH
  /api/home/settings` drops it and answers without it, and the frontend's merge puts the default back: the toggle
  in the settings panel turns itself off again. It fails safe (terminal clipboard writes stay refused, and so does
  `pane.copy` from a host), but the opt-in cannot be used.

### cli

- `daemon stop` exits 0 when SIGTERM fails (`main.rs:521-523`).
- **Fixed in `cli-control`:** the shared bounded HTTP client preserves non-JSON 401/403 errors, and incomplete explicit address/token pairs fail as usage errors.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: `issue-bootstrap` without a token file creates a fresh token that cannot match the running daemon
  (`main.rs:295`), which ends in a confusing auth failure.
- Daemon liveness is a bare `kill(pid, 0)` (`daemon/mod.rs:73`); after PID reuse a stale info file counts as live.
- `send-keys` cannot send a literal `\n` (no backslash escape, `main.rs:330`).
- **Fixed in `cli-control`:** `split -H` help now says left/right; the default still stacks panes.
- Missing pane/screen targets are sent as empty IDs and rejected by the server instead of failing locally.

### server-modes

#### Desktop handoff listener failures

- **Fixed (2026-12-19, `desktop-screen-handoff`, found on `42964d70`).** A temporary
  `EMFILE` on the helper's listener propagates out of `serve` in
  `native/helper/handoff/lifetime.rs`. Runtime shutdown kills even retained shells.
  Reproduced with an isolated helper after `keep` and desktop exit. Verify the shell
  and catalog, temporarily lower only that helper's soft descriptor limit, connect
  once to its private listener and restore the limit. The shell died and the catalog
  emptied. The helper now retries. The regression test verifies the same PID and successful resume.
- **Fixed alongside (2026-12-19, `desktop-screen-handoff`).** The daemon broker's
  accept loop in `native/helper/handoff/broker.rs` also exited on a single error.
  It now retries. The process test forces descriptor exhaustion on the broker and
  confirms that listing and attaching recover without a restart.

- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: `serve` panics via `unwrap` on a bind failure instead of printing a clean error (`main.rs:496`).
- Because session status never becomes "exited" (see workspace-model), restore respawns sessions whose process had
  already exited while the pane stayed open (`daemon/mod.rs:108`).
- **Resolved by shell removal (2026-11-15, `remove-tauri-shell`); browser credentials also removed by `remove-browser-access`.** Historical Windows re-entry handed out a spent bootstrap code: `windows_wsl.rs:958-967` returns the stored URL whose code
  was already redeemed, and the launcher never sends the `bootstrap` stdin line the server supports
  (contradicting the comment at `main.rs:797-806`).
- `startedAt` / `daemon status` show raw Unix seconds; `chrono_now` claims ISO 8601 (`main.rs:1215`).
- **A `state.json` with a record this version does not know is dropped as a whole** (found on 2026-11-06 with
  `splitty-open`). `load_state` returns `None` on any parse error (`daemon/persistence.rs`), so a pane role or a
  viewer `source` kind written by a newer version, after a downgrade, starts an empty workspace, and the next
  change overwrites the file. Tolerant variants or a backup of the unreadable file would keep it.
- **A daemon drops the settings a newer version added as soon as it starts** (found on 2026-11-12 by
  `version-skew-smoke-test`; lines as of 0.3.2). The daemon reads `config.toml` at startup
  (`service/runtime.rs:26`), and `config::load` saves it again through the settings this version knows
  (`config/settings.rs:863-874`; `update_at` at `:1002-1011` does the same on every change). After a 0.3.2 daemon
  had set `terminal.theme_dark`, a 0.3.1 daemon started on the same files and nothing else changed, and 0.3.2
  showed the default again. The values the older version knows survive beside an unknown key
  (`tests/version_skew.rs` checks that). Keeping unknown keys through a save, or saving only on a migration or a
  change, would keep them.
- **Debug logs carry client text** (found on 2026-11-06): the mux handler logs every op at debug level, including
  a scratchpad's text and a viewer pane's terminal selection.
- **A macOS host detects no listening ports** (found on 2026-10-19 with `remote-macos-hosts`). The port scan reads
  `/proc` only (`pty/ports.rs`), so a Mac host's caption and Hosts panel offer no detected ports and
  `remote.autoForwardPorts` forwards nothing there; forwarding a port by number works. Candidate fix: `lsof -nP
  -iTCP -sTCP:LISTEN` for the sessions' process trees, as `procinfo.rs` already uses `lsof` for the cwd.
- **Agent sockets are too long under `~/Library/Application Support` on macOS** (found on 2026-10-19 with
  `remote-macos-hosts`). Without `XDG_RUNTIME_DIR`, the desktop app's and a CLI daemon's control directory is
  `~/Library/Application Support/splitty/run/`, and `agent-<uuid>.sock` there exceeds the 104 bytes of a macOS socket
  address for user names longer than about 8 characters, so agent grants fail. A hub's server on a Mac uses
  `~/.config/splitty/run/` and is not affected. Not reproduced yet.
- **Fixed (2027-01-01, present since `desktop-screen-handoff`): the forwards of a desktop app outlived it.** Its
  private service ended with `process::exit` as soon as the app had quit, while a loop that looks for listening
  ports every two seconds still held the hub. So nobody had ended the `ssh` of its forwards, and each kept its
  connection and its local port, where the next app then found it taken. `Runtime::close` now ends them
  (`Hub::close`), also when the service gets a SIGTERM (`no_ssh_outlives_the_service_of_an_app`).
- **Fixed (2027-01-01): a service that was killed left the `ssh` of its forwards behind.** `ssh -N -L` reads nothing
  from its parent and did not notice; that of a host stream or a shared port ends with its standard input. It now
  joins the process group of a shell that kills the group once the service is gone (`tunnel::guard` in
  `splitty-remote`). A service killed with a host, a terminal and a forward open left no process.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Fixed (2026-10-14): `splitty serve` ignored SIGTERM** (found while checking the remote screens by hand). Only
  Ctrl+C shut it down; a `kill` or a service manager's stop ended the process at once, and the hub's forward `ssh`
  processes lived on, holding their local ports, so the next server forwarded the same host port to another one.
  `serve` now shuts down the same way on SIGTERM (`main.rs`, `shutdown_signal`); SIGKILL still leaves them behind.

### terminal-sessions

- **Open (2026-12-18, `server-terminal-state`). Keeper resize timeout.** If the keeper applies the
  temporary redraw size but its acknowledgement times out, the resize policy may skip the restore
  and leave the PTY one row too tall. Delay the acknowledgement and check the actual PTY size against
  the policy after reconnecting.
- **Open (2026-12-27). "Always for this host" is not merged.** A page that a program on an SSH host opens asks
  once for each port. The branch `feat/host-pages-without-question` lets a user give that up for a host
  (OpenSpec change `host-pages-without-question` there, with its design and three reviews). Its last review
  failed: after "Stop" the same page could open its forward again by itself. It also conflicts with
  `open-any-page` by now (`viewer/page.rs`, `ports.rs`, `settings.rs`). Begin with a simpler version.
- **Resolved in `smooth-agent-chat` on 2026-12-29. An `agentctl` message could look like a record of Claude Code.**
  `workspace/agent/chat/records.rs` checks the envelope before interpreting the text, preserves the sender
  and excludes peer messages from delivery confirmation.
- **Open (2026-12-27). Tests with ports of their own fail now and then on a loaded machine.** `free_port` in the
  tests of `splitty-server` names a port that something else can take before the test uses it, for example
  `a_failed_forward_is_answered_with_its_code_and_hint`. Keep the port bound until its use where possible.
  Likewise by the clock: `a_page_asks_a_server_that_does_not_answer_again` takes the two seconds after a click for
  granted, which a slow drawing uses up.
- **Open (2026-12-26, `open-any-page`). Addresses with brackets in a chat.** `named_addresses` splits a message
  at brackets, so its menu offers no page of `http://[::1]:3000/` and a cut one of `https://example.com/a_(b)`.
  Compare with the links that the chat itself recognizes.
- **Open (2026-12-26, `open-any-page`). A page pane can name the address before.** `Home::next` lets an
  engine go to an address of more than 16 KiB, which `Home::address` cannot read, so the pane's field and
  "Open in browser" keep the one before. Follow a link with a fragment of 17 KiB to another server, and
  either refuse it or show the server.
- **Open (2026-12-26). Sessions from before a restart of the service have no snapshot.** A keeper hands over the
  last MiB of output, so for a session that has printed more `VirtualTerminal` stays without a screen until its
  end. Each attach and each viewer that falls behind gets up to that MiB and a redraw instead of a few KiB.
  Take the screen up again where a program clears all of it at a known size, and check that no part of the
  state from before is missing (margins, character sets, the other screen).
- **Open (2026-12-26). Height changes on the primary screen.** With history and the cursor above the
  last row, `avt` takes a row out of the history when the terminal grows, and drops the last row when
  it shrinks. Ghostty adds an empty row below. After one row more and one less, a program that has not
  redrawn stands one row lower in the server's snapshot than in a window that was there all along.
  The alternate screen is not affected. Compare both at the same boundary and give the server's
  terminal Ghostty's rule.
- **Open (2026-12-18, `server-terminal-state`). Saved autowrap.** After `CSI ?7l ESC 7 CSI ?7h ESC 8`,
  output after a snapshot can overwrite the last column where uninterrupted Ghostty wraps.
  Compare the next line on both paths with autowrap initially enabled and disabled.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Links in a terminal of the web client had to be copied by hand** (seen 2026-10-14). Found and fixed the
  same day: OSC 8 hyperlinks asked with `window.confirm` and a local pane's OSC 8 links took xterm's
  `window.open()`; the ghostty-web renderer gave local panes no links at all. All now go through
  `lib/terminal/hyperlinks.ts` and `openExternalTarget`. Long URLs that a TUI hard-wraps were
  matched only up to the line break; sessions now start with `FORCE_HYPERLINK=1`, so Claude Code sends them as
  OSC 8 hyperlinks that open whole from every line (Codex sends them without it). Plain text that a program wraps
  itself is still matched per line, and xterm.js underlines only the hovered line of a wrapped hyperlink.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **The pane menu's Paste and the `pane.paste` command paste nothing in Chromium and Edge** (verified in
  Chromium on 2026-10-15): both call `navigator.clipboard.readText()`
  (`lib/context_menus.ts`, `Workspace.svelte`), which the page's own `Permissions-Policy: clipboard-read=()` blocks
  ("The Clipboard API has been blocked because of a permissions policy"). The paste shortcuts work, since they use
  the browser's `paste` event. Option: drop the menu entry and the command.
- Notifications (`process.idle`, `process.finished`, `session.exited`) only exist for sessions some connection
  streams: the engine tracks a session from `create`/`attach` on, and the watchers that feed it run per stream
  (`protocol/dispatcher.rs`). Output, title and OSC 133 state are captured without a client, but a session nobody
  streams notifies nobody. Follow-up in `terminal-intelligence`.
- **Fixed in `program-status`: the BEL that ends an OSC the scanner does not read counted as a bell** (found by
  reading the code on 2026-11-12): for an OSC number other than 0, 2 and 133 the scanner went back to its idle
  state at the `;` (`pty/osc.rs`), so it counted the BEL that ends the sequence as a standalone bell and the
  session's streams got a `bell` event, for every BEL-terminated OSC 7, 8, 9, 777, 7501 or 21337. The same held for
  an OSC number of five digits (OSC 21337) and for a title or OSC 133 payload over its limit. The scanner now reads
  every OSC to its end (BEL, `ESC \`, CAN, SUB, or an ESC that begins another sequence) and never counts the BEL
  that ends one. It also no longer takes the byte 0x9d as an OSC introducer, which in UTF-8 output is part of a
  character (such as `Ý`), so a BEL after such a character is a bell again.
- **Fixed in `cli-control`:** the lifecycle owner reports actual exit codes and signals, including when output EOF and process exit arrive in either order.
- `close` does not kill the process, it only hangs up the terminal (SIGHUP to the shell and the foreground process
  group); processes that ignore SIGHUP survive, and until they exit they also keep the session's reader thread,
  PTY and scrollback alive (`pty/session.rs`).
- The pane-to-session lookup for `create` with `paneId` is never wired in production, so such a `create` always
  starts a new random session instead of reusing the pane's (`dispatcher.rs:138-150`).
- `shell_name` claims to be case-insensitive but is not (`pty/startup.rs:75-87`).
- **Fixed: TUIs such as Claude Code and Codex rendered garbled** (escape sequence tails such as `;153;153;153m`
  shown as text, lines shifted or duplicated) until a resize made them repaint (2026-11-06). Causes, in
  `frontend/src/lib/terminal/` unless named otherwise. The web-only causes below are
  resolved by removal (2026-11-15, `remove-browser-access`); sizing and Rust replay
  fixes remain applicable to native clients and `splitty attach`:
  - panes on an inactive screen took a new size into their emulator without reporting it, and a resize overtook
    output still batched or still in xterm.js's parser (`terminal_session.ts`, `ordered_output.ts`);
  - the synchronized update (DEC 2026) around each frame's batch landed inside a sequence that the frame boundary
    split, or right before a REP, and its ESC[?2026l ended a synchronized update of the program's own;
  - xterm.js 6.0 drops a character whose write ends after its bytes E2 80 (`…`, `—`, `’`), also at every 128 KiB of
    a larger write; batches now end between characters;
  - the reset written when the alternate screen ends came after the batch being parsed, possibly inside a sequence;
  - the replay's end cancelled with CAN a sequence that the live output went on with (`replay_output.ts`, and
    `pty/replay.rs` for `splitty attach`);
  - widths came from the graphemes addon's plain "15" provider, which gives combining marks and the emoji variation
    selector a column of their own (`⚠️` took three columns, the programs count two), and were set only after the
    addons had loaded asynchronously;
  - the emulator took a reported size before the server answered, so output written for the old size was parsed at
    the new one;
  - once the size arbiter had forgotten a session (no connection reports a size for it or streams it, as after a
    reconnect or a new window), the report after an attach set the PTY to the size it had, so `redraw: true` made
    nobody redraw; it now nudges then (`protocol/sizing.rs`);
  - a failed resize counted as applied and was published, and the same report was skipped later; the PTY now keeps
    its size and the arbiter tries again (`protocol/sizing.rs`);
  - the replay filters did not end a sequence at CAN, SUB or an ESC, so a query after a sequence that never ended
    got through, and a cancelled clipboard write swallowed the output after it (`replay_output.ts`,
    `pty/replay.rs`).
- Still open from the same review:
  - **Fixed (2026-11-23, `reconnect-and-host-connect`): no `size` before the replay of a session the size
    arbiter forgot.** The PTY session remembers its last resize (`SessionHandle::size`) and an attach seeds the
    arbiter with it; a session adopted from a keeper after a daemon restart starts with the size
    the keeper tells in its hello. With `server-terminal-state` a new session also records its initial PTY size before reading output.
  - **Fixed (2026-11-23, `reconnect-and-host-connect`): the redraw after an attach redrew nothing in many
    programs.** It resized the PTY by one row and straight back, so a program that reads the size when it handles
    the signal found it unchanged. The two resizes are 300 ms apart now (`NUDGE` in `protocol/sizing.rs`). A
    client of a server without `pty-size-v1` still sends its two resizes back to back
    (`report_size` in `native_workspace/source.rs`).
  - **Open (2026-11-23): the first shared local port on a host whose daemon's own server is used uploads the
    client's server without a progress report** (`reverse_tunnel` in `hub/connector.rs`): the relay is the
    client's, and before `reconnect-and-host-connect` that server was always installed by then.
  - **Legacy streams only (`server-terminal-state` orders applied sizes with output on opted-in streams).** The legacy server path resizes the PTY, publishes the size and streams
    output on separate tasks (`protocol/sizing.rs`, `watch_size` and `stream_output` in `protocol/dispatcher.rs`),
    and the `watch` channel coalesces sizes, so a client can parse a repaint at the old size or old output at the
    new one.
  - **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **A reattach can show old live frames before the replay.** Frames sent before the server handled `detach` that
    arrive after the new `attach` count as replay (`attach_registry.ts`), so the fresh emulator gets them twice, the
    first copy possibly starting inside a sequence. Happens when a snapshot rebuilds a screen while a session
    writes; a fix needs a marker for the replay's start.
  - **The replay starts wherever the ring cut**, possibly inside a sequence (`pty/ringbuffer.rs`). Since
    `replay-terminal-modes` the server restores the input, cursor and screen modes ahead of it (`pty/modes.rs`),
    but not the screen contents, scrolling region, tab stops, character sets or colors set before it. After a daemon
    restart modes older than the keeper's buffer are lost, and `splitty attach` straight to a keeper gets no restore
    (RTM-1).
  - **Fixed (2026-11-12): the replay filters kept some report requests.** `csi_has_side_effect` in
    `pty/replay.rs`, and `replay_output.ts` with the same rules, now also drop the kitty keyboard query `CSI ? u`,
    XTVERSION (`CSI > q`) and the cell size report `CSI 16 t`, which programs send at startup; replayed under
    `splitty attach` they made the user's terminal type its answers into the session.
  - **`splitty attach` pops one kitty keyboard level on exit**: its reset sends `CSI < u` once
    (`cli/attach/terminal.rs`), so a program that pushed several levels leaves the outer terminal with the rest.
  - **XTSAVE and XTRESTORE are not tracked** (`CSI ? Pm s`, `CSI ? Pm r`): the mode tracker (`pty/modes.rs`)
    ignores them, so it misses a mode change made through XTRESTORE, and a replay starts with that mode as it was
    before the change.
  - **Keeper recovery continues across lost bytes**: `lost: true` is only logged, and the remaining bytes go to the
    running streams (`keeper/client.rs`).
  - **A keeper replay above 8 MiB is cut silently** (`install` and `MAX_BEHIND` in `keeper/process.rs`), only with a
    scrollback size above that.
  - **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Output after `created` can be lost** when the native IPC delivers it in the same chunk as `created`: the view
    is wired only after the awaited promise (`createTerminalSession` in `terminal_mount.ts`). Affects the direct
    spawn path, not panes the server spawns.
  - **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Output is credited before xterm.js parses it**; past xterm.js's 50 MB write buffer limit a write throws and
    its batch is lost (`native_socket.ts`, `ordered_output.ts`).
- Not specced yet: shell-integration injection (`ZDOTDIR`, the Bash startup bootstrap and
  `SPLITTY_SHELL_INTEGRATION` in `pty/session.rs`). Belongs to a later terminal-intelligence capability.
- **A snapshot can differ from the live screen in rare cases** (2026-12-24, found by comparing snapshots of random
  screens with uninterrupted output in libghostty-vt). The server's `avt` and the client's engine disagree about
  `CSI K` while a full row waits to wrap (the engine erases the last cell and drops the wrap), `CSI ? 1049 h` or `l`
  while that screen is already shown, a scrolling region that ends below the screen, and a double-width character
  that does not fit the end of a row. A client that attaches later then shows other text than one that followed
  live, until the program repaints. Check: feed `12345` and `CSI K`, then `6`, at five columns to
  `VirtualTerminal` and feed its snapshot to one `Engine` and the bytes to another.

### access-control

Hardening candidates, not open holes.

- **An SSH configuration that sends `SPLITTY_*` breaks a remote screen** (2027-01-01, `run-jobs-on-hosts`).
  The window gives `ssh` the address and the token of its password helper in the environment
  (`askpass::configure` in `crates/splitty-remote/src/askpass.rs`). With `SendEnv SPLITTY_*` or `SendEnv *`
  and a host that accepts them they go there as well, and the `splitty` on the host takes itself for the
  helper and exits. OpenSSH cannot take a pattern of the configuration back from the command line. To see
  it, add both options to the configurations in `crates/splitty-server/tests/remote_connect.rs`. Job
  commands with `--host` have no helper and leave these variables out.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **The session cookie reaches every server on `127.0.0.1`** (found while planning `remote-screens`).
  Cookies are not port-scoped, so the browser sends `splitty-session` to any loopback server it visits,
  for example a dev server in a Docker container. SR-31 stops *page script* from other ports (Fetch
  Metadata), but such a *server* receives the cookie in the request header and can replay it outside a
  browser: `/api` without `Origin` is allowed, and a non-browser client can set the WebSocket `Origin`
  freely. Locally that is a shell on the PC; through `splitty connect` it is a shell on the remote host.
  Side effect: two Splitty servers in one browser profile log each other out (same cookie name and
  host). The native app is not affected: it uses no browser credentials. What remains is the browser path
  (`serve`, `connect`) in a profile shared with other loopback servers; the planned `remote-screens` hub
  avoids remote cookies entirely. Possible mitigation: a second, origin-bound secret (sessionStorage is
  port-scoped) required next to the cookie, a deliberate MODIFIED of `access-control`.

- The server never sets `SPLITTY_TOKEN`/`SPLITTY_SERVER` for panes but does not scrub them from its own inherited
  environment either (`pty/session.rs:110-119`).
- The control socket's peer-uid check only exists on Linux; elsewhere only file modes protect it
  (`control.rs:137-144`). SECURITY.md describes the check without that limitation.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: `--token` accepts any value, without a minimum length (`main.rs:286-288`).
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: Browser sessions never expire and cannot be revoked short of a restart; the session store is unbounded
  (`http/session.rs`).
- `state.json` and `daemon.log` are written with the default umask, protected only by the 0700 directory
  (`daemon/persistence.rs:23-26`, `main.rs:1017-1021`).
- `grant_command_allowed` lets layout commands through to grant sockets whose routes answer 404 there, so an agent
  under a grant gets a not-found error instead of a refusal (found on 2026-11-06).
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: Binding `[::1]` passes the loopback and Host checks, but the origin allowlist only has `127.0.0.1`/`localhost`
  (`http/mod.rs:61-66`), so the UI gets 403 from its own server. Broken, not insecure.
- Not specced yet, needs a capability decision (likely a future capability of the native app): OSC 52 clipboard
  policy, link scheme checks, template command confirmation, WSL protections (non-root default user, credential
  redaction in logs).
- **An invalid host target over the owner connection has no `remote.error`** (found 2026-11-15,
  `remove-browser-access`). SSH Target Validation specifies `remote.error` with code `invalid_target`.
  A daemon's client endpoint answers so; the owner backend (`native/helper/owner.rs`) closes the
  stream with the plain message "invalid owner host target". No SSH starts either way, and the
  desktop app validates targets before it opens a stream.
- Two gaps in the reservation of shared ports (`tunnel/exposure/registry.rs`), found in review on 2027-01-01 and not
  fixed; both need a rare moment and weaken Forwarding Reservation Lifetime:
  - `Share::start` takes every error of `Worker::spawn` as proof that no process exists. Tokio can also fail after it
    started the process (registering its pipes, a runtime that shuts down); the `ssh` then lives on without a
    reservation. To check: start a worker while the runtime shuts down. Clear the generation only where no process started.
  - `Registry::conflict` compares a share only with gateways. After a crash between start and publication a second
    share of the same port is admitted, although the spec refuses it until the first `ssh` is known to have ended.
    Sharing one port with several hosts at the same time must stay possible or be decided against.

### packaging and releases

- **A release takes 50 to 93 minutes** (2027-01-01, the runs of v0.7.18, v0.7.19 and v0.8.0-rc.1). Every app
  waits for the job that first tests the workspace and then builds the server payloads (14 to 43 minutes, in one run
  13 of 29 for the tests). The app for Intel Macs comes last with 32 to 48 minutes, while the one for Apple silicon
  takes 15 to 25. Two candidates, neither tried: run the tests beside the payloads and let only the publication wait
  for both, and build the Intel app on a runner with Apple silicon. The second still needs the agent sessions and the
  signed app's update offers checked on that architecture. `gh run view ID --json jobs` has the times.
- **Fixed (2026-10-15): every build was version 0.1.0.** A host keeps the server of the client's version once
  installed (`~/.local/share/splitty/remote/<version>/`) and only flags a daemon of *another* version, so an updated
  client went on using a host's older server of the same version without a word. The Windows setup also saw no
  newer version and offered only a reinstall. `scripts/release.sh <version>` now sets one version everywhere and
  tags it, and the release workflow refuses a tag that does not match the version files.
- **The Windows release is unsigned, so Smart App Control blocks it** where it is on (2026-10-15). It also blocks
  a local build's build scripts
  ("An Application Control policy has blocked this file", os error 4551). SmartScreen only warns; Smart App Control
  cannot be clicked through, only turned off. Options: the SignPath Foundation (free for open-source projects, needs
  the public repository and a code signing policy page) or Azure Artifact Signing (paid; open to individuals in the
  US and Canada only, to organizations in the EU).
- **A same-version rebuild replaces a host's server but not its running daemon** (found 2026-10-29). A local build
  keeps the version and changes the payload, so the hub reinstalls the host's `remote/<version>/` (moving the old
  directory away and deleting it) and leaves the running, "compatible" daemon alone; Update is offered only for
  another version. That daemon then runs from a deleted file without the new build's features. It also lost the CLI
  on PATH and the shell integration for new shells, fixed in `dba2caa` (the executable is resolved at startup).
  Workaround: `~/.local/share/splitty/remote/<version>/splitty daemon stop` on the host (sessions survive in their
  keepers), then reconnect. Fix candidates: compare the payload hash, not only the version, before calling a daemon
  compatible.
- **Old WSL backends are never removed.** The Windows app unpacks every new archive next to the previous ones in
  `~/.local/share/splitty/desktop/` and only moves the `<version>` link (`windows_wsl.rs`, `provision_backend`);
  four leftovers of 0.1.0 builds were found in one distribution. Uninstalling Splitty leaves them too.
- **A local Windows setup builds its four server payloads one after another** (found on 2026-11-14).
  `packaging/windows/build.ps1` runs `build-wsl-payload.sh` for `aarch64`, `darwin-aarch64` and
  `darwin-x86_64` and then for `x86_64`, each a release build of the workspace's own crates of about a minute;
  with the Windows app that is most of the six to seven minutes of a setup. A release changes the version of
  every crate, so none of it is reused from the build before. The first three do not depend on each other and
  could run at once (each target has its own directory under `target/`), and a switch that leaves out the
  payloads a machine's hosts do not need would shorten a local build further; a host of a left-out system
  would then need the release's setup.

- **An exception of the dependency audit is to be dropped: `zbus` (RUSTSEC-2026-0724)** (2026-12-28). A message with an
  unknown header field could end the Linux app's connection to D-Bus. Both locked versions have the fix, 5.19.1 and
  6.9.0, but the advisory names only 6.9.0, so `deny.toml` ignores it. `cargo deny` warns once the advisory no longer
  matches; look again on 2027-01-11.

### processes and sockets on macOS

- **Apple Bash does not restore the Splitty CLI path through the current startup integration**
  (reproduced 2026-11-03 on baseline `cc66e97`). The actual macOS
  `cli_path_survives_bash_and_zsh_startup_without_editing_user_files` test runs the
  user's Bash profile but cannot find `__splitty_restore_cli_path` or the CLI.
  The same failure occurs on the native-transport branch. The startup code and
  test are unchanged. Apple's Bash 3.2 startup code shadows `posixly_correct`
  inside the interactive startup block, bypassing the `ENV` integration path
  used with `--posix` ([Apple Bash source](https://github.com/apple-oss-distributions/bash/blob/main/bash-3.2/shell.c#L1041)).
  Fixed by the separate startup bootstrap in `50470d1`, preserving login-shell
  state and profile selection without POSIX mode. Actual macOS CI run
  41734365955 passes the CLI-path, environment and history regressions.
- **The final-output PTY test assumes a background writer survives session-leader exit**
  (reproduced 2026-11-03 on baseline `cc66e97`). On macOS,
  `logs_keep_final_bytes_when_the_process_exits_before_capture_ends` already sees
  output capture complete before the fixture releases its background writer.
  The same assertion fails on the native-transport branch. Darwin revokes the
  controlling terminal when its session leader exits, independently of whether
  the background writer ignores SIGHUP ([Darwin exit source](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exit.c#L2140)).
  Fixed in `bff1069` by separating deterministic process-result-before-reader-EOF
  ordering from real PTY final-byte capture before exit. Both cases pass on
  actual macOS in run 41734365955. The production reader still respects real EOF;
  the earlier failure did not establish a product loss-of-final-bytes regression.

- **A spawned child can hold a port this process just released** (found 2026-10-28). On macOS, Rust sets
  close-on-exec only after `socket()` and `accept()`, and `posix_spawn` copies the parent's descriptors until the
  child executes. A port a thread releases while another thread spawns a process stays busy for tens of
  microseconds, and for the child's whole life when the spawn falls between `socket()` and close-on-exec. Measured:
  357 of 85 385 release-and-rebind attempts failed beside 98 `sh` spawns (held 17 µs to 31 ms), none without
  spawns. Tests that release a port and bind it again at once fail on macOS for this when neighbouring tests spawn:
  `splitty-remote`'s tunnel tests in 10 of 10 parallel runs with
  `a_delayed_ssh_and_competing_ipv4_listener_are_not_forward_readiness` (which spawns `sh`), 1 of 10 without it, and
  the forward tests of `splitty-server`'s `http::tests` alike; all pass with `--test-threads=1`, and in parallel on
  Linux. In production, an `ssh` the hub spawns could, rarely, keep another forward's reservation or a connection
  accepted at that moment open for its lifetime, since the hub's `ssh` children do not close inherited
  descriptors.

### native app

- **A picture replaces what was copied while it was on its way** (2026-12-31, `extend-palette-commands`).
  *Copy Screenshot* turns a frame into a PNG first, which takes a moment, and *Copy Picture* in a chat waits for
  the host of the picture. A text that is copied meanwhile, in Splitty or in another program, is gone then. Of two
  pictures the newer one stays (`Turn` in `workspace/picture/taking.rs`). To check: copy a picture of a chat on a
  slow host, then a text, wait and paste. On Windows `GetClipboardSequenceNumber` tells whether something else has
  come in between.

- **Legacy Alt+Shift with a letter can lose Shift** (2026-12-29, `mac-option-as-alt`).
  The Linux encoder probe with the lowercase base key produced the same bytes for Alt+B and
  Alt+Shift+B. A shell cannot distinguish them when the platform reports Shift separately.
  macOS now supplies uppercase text for that event. Check which Linux and Windows layouts
  report a lowercase key with Shift and compare both shortcuts with the terminal in legacy mode.
- **API write failures and queued replies** (2026-12-29, `recover-local-api-streams`). Orderly EOF
  permits draining received replies. A hard writer failure can instead cancel a queued reply and leave
  a write unconfirmed until the next read. Exercise both close orders with a pending settings write
  and a queued confirmation in the runtime. Check that the mutation is never repeated.
- **Repeated settings failures during a prolonged outage** (2026-12-29, `recover-local-api-streams`).
  Hold the settings endpoint unavailable for several retries and check whether duplicate notices
  reach the window while edits wait for reconnection. Coalesce notices if they accumulate.

- **A second move can go out before the first one is confirmed** (2026-12-27, `maximize-and-minimize-groups`, read
  in the code). Choosing a tab clears `pending_move` (`select_tab` in `crates/splitty-client-core/src/workspace.rs`),
  which also holds back the next move. Until the answer the window shows a new group under an ID of its own, so a move
  into that group is rejected by the service, with a message. Cancel only the focus there, as maximizing and minimizing
  do (`cancel_move_focus`), and check that no move waits for ever when the answer shows another layout.
- **The first words of a conversation can become a draft that nobody finds again** (found on 2026-12-25 during
  `calm-remote-reconnect`). A new conversation has a name before its host has a record of it. If its connection
  is lost then and the terminal shows another conversation after the return, what was typed for the first one
  is a draft under a name that no list shows. Nothing says so. Offer such drafts where the conversation was, or
  move them to the next one. Check with the scripted CLI of `workspace/agent/link/tests.rs`.
- **The open overview of agents empties while a host is away** (found on 2026-12-25 during
  `calm-remote-reconnect`). The strips and the marks in the tabs stay, but the list in the header reads the
  helper of the current connection only (`Source::index` in `crates/splitty-gpui/src/workspace/agent/menu.rs`),
  so the rows of that host go and come back. Let it read what `note_agents` keeps. Check with an open
  overview and a short loss.
- **Pictures whose upload is cut off bring their message back** (found on 2026-12-25 during
  `calm-remote-reconnect`). A message that is typed when the connection ends goes on after the return. One whose
  pictures are still travelling comes back to the composer with "Images not sent", and its user sends it
  again. Nothing is lost. Let `stored` in `crates/splitty-gpui/src/workspace/agent/outgoing.rs` set
  `to_store` once more where the connection has ended. Check with a large picture and a loss during the
  upload.
- **A flood of answers ends the reader of a host until its next connection** (found on 2026-12-25 during
  `calm-remote-reconnect`, read in the code). All chats of a host share room for 16 answers that nobody has
  taken yet (`Hub::start_remote` and `Remote::event` in `crates/splitty-agent/src/bridge.rs`). One more ends
  the reader. The terminals go on, and the chats keep their pages and say that the history is unavailable. No
  trial has met it. Let the connection wait for room, or keep only the newest state of each chat. Check with a
  reader that is held up while several agents write.
- **Resolved in `find-in-pane` on 2026-12-28. Chat search missed answers in progress** (found during
  `stream-agent-text` on 2026-12-25). Search includes visible writing alongside recorded messages.
  The view test `find_sees_words_before_and_after_the_record` checks both phases.
- **Resolved in `smooth-agent-chat` on 2026-12-29. A growing answer could lose the passage in sight when the chat
  changed width.** Live text has a measured row too. The view test
  `a_passage_in_a_live_answer_stays_in_view_across_a_resize` follows a passage through growth and resizing.
- **Resolved in `smooth-agent-chat` on 2026-12-29. A Codex answer could miss its first step.** The adapter keeps
  early text events until the response to `thread/resume` confirms the thread. A test service sends events
  before the response, including one for another thread.
- **An update of growing text names what it continues by its length only** (found on 2026-12-25 in the review of
  `stream-agent-text`). If the replacement of a text by another one of the same length were lost, the next piece
  would continue the wrong text. The pipes deliver in order and end on a loss, so this is not known to happen.
  A checksum of the text in `Output::Writing` (`crates/splitty-agent/src/bridge/shared.rs`) would rule it out.
- **Fixed (2026-12-25): a running document lost its reading position on macOS.** WebKit showed the new version
  from its top after `reload()`: a CI run saw a navigation of the kind `reload`, the full height, and no scroll
  event. Now a script in a world of the app's own keeps the position (`KEEP_POSITION` in
  `crates/splitty-gpui/src/web_view/macos/document.rs`). `tests/web_view.rs` expects it on both systems, and the
  macOS job runs it in WebKit.
- **`Alt+R` does not reach the window where NVIDIA's overlay is on** (seen on 2026-12-24, Windows 11). The
  overlay takes the key in the whole system and shows its statistics instead, so the default key of Arrange
  Panes does nothing. The palette starts the mode, and the key can be changed in the settings. Choose
  another default on Windows, or name the conflict in `docs/keyboard.md`. Check with the overlay on: the key
  puts a frame around the focused pane.
- **The answer to an SSH question can get lost** (found on 2026-12-24 in the review of `update-gpui-kit`,
  reproduced in a test). `show_ssh_prompts` (`crates/splitty-gpui/src/workspace.rs`) drops an answer or a
  cancel when the command queue is full. The dialog is gone then, the service still waits, and
  `Prompts::show` (`askpass.rs`) does not ask again while the question is listed. Let the answer wait for a
  place in the queue. Check with a full queue: close the dialog, free the queue, expect one
  `AnswerSshPrompt`.
- **Fixed (2026-12-30): X11 dropped a key release** (found on 2026-12-24 in the review of `update-gpui-kit`).
  GPUI holds a release back to recognize key repeats, and a release of another key right after it took its
  place (`X11EventBatch::read`, `vendor/gpui_platform_linux/src/linux/x11/client.rs`, as upstream). A key
  that ends a recording with its release needs it. Still open there: a keymap change can come after an event
  that followed it, which has no effect today.
- **Fixed (2026-12-25): a review asked for before the viewer had read its file said that the document
  changed.** The window recorded the version a wait was seen at (`refresh_viewer_notes`,
  `crates/splitty-gpui/src/workspace/viewer/notes.rs`) before its first read, so that read counted as a
  change, for the user and in the answer to the process. Now the first version read is the one under review.
- **Ctrl+Enter does not save a suggested change** (found on 2026-11-20 while recording the README's clips).
  In the review panel it saves a comment, but in the replacement field of Suggest change only the Add button
  does.
- **Fixed (2026-11-14): a replay before a view's first layout was parsed at 80×24.** A server that decides
  sizes sends a session's PTY size before its replay, and the terminal view takes that grid so the replay is
  read at the size it was written at. A view without a layout yet only stored the size (`set_pty_size`,
  `crates/splitty-gpui/src/terminal.rs`): a new view starts at 80×24 and a view reset for a reconnect keeps
  its old grid, and the output that streams before the layout, as for a host's Screen that reconnects while
  another Screen is shown, was parsed at that grid and rewrapped afterwards. Programs that draw with cursor
  movement showed scattered text. The view now takes the PTY's grid at once; the first layout still sizes it
  and reports the pane's size (`a_pty_size_reaches_the_emulator_before_the_first_layout`). A server without
  `pty-size-v1` sends no size, so its replay is still parsed at the view's own grid.
- **A pane shown again is first reported at its size from before it was hidden** (found on 2026-11-14, read
  in the code, not observed). The native worker keeps a session's last measured size while the session stays
  routed (`sizes`, `crates/splitty-client-core/src/native_workspace/source.rs`) and `reconcile` reports a
  shown pane as soon as it has one. A pane hidden with its Screen or behind a maximized slot and shown again
  after the window changed size is reported at the old size until the window measures it, so its PTY can
  change size twice. Dropping the measured size with the `hide`, as a route refresh does, would leave the
  first report to the measurement. The background tabs of a shown tab group are not affected: they follow
  the shown tab's size and are not hidden.
- **Fixed (2026-11-12): a scratchpad on a host's Screen was never saved and lost its text at once.** The native
  window's gate for commands to a host (`Remotes::command`, `native_workspace/remote.rs`) did not list
  `SetScratchpad`, so every save from a pane of a remote Screen was refused before it reached the host; the
  refusal went to the host's diagnostic, not to the window's status line. The text lived in the editor alone
  until the next workspace update more than two seconds after the last save, when the window took the Screen's
  snapshot, which still held the old text, in its place (`reconcile_scratchpads`,
  `crates/splitty-gpui/src/workspace/scratchpad.rs`). The gate now admits the save; an in-process test sends
  one through the gate to a service and reads it back from the snapshot
  (`a_scratchpad_save_on_a_remote_screen_reaches_its_host`). Local Screens were not affected.
- **A scratchpad save that is not applied still loses its text** (found on 2026-11-12). The native window clears
  an editor's unsaved mark when it hands the save to its worker (`flush_scratchpad`) and never learns whether
  the save was applied. A save refused later (a close in progress, a replaced connection, a full command
  queue, a host that rejects the op) leaves text that the next snapshot replaces after the two seconds in
  which a saved text outlasts older snapshots. Keeping the mark until a snapshot shows the saved text, or taking
  a snapshot's text only when it differs from the last one taken, would keep the edit.
- **The native window offers scratchpads without `scratchpad-v1`** (found on 2026-11-12). `session-scratchpad`
  lets a client offer a server's scratchpads only when the server announced the capability; the native window
  does not read it, so on a host whose daemon does not know `set_scratchpad` the text is typed, never kept,
  and replaced by the next snapshot.
- **The native zoom keeps a built-in range** (found on 2026-11-13). Settings edits follow the server's
  metadata, but the window shows a stored `appearance.zoom` outside 0.5 to 3.0 at 1.0, and its zoom keys step
  only through the built-in steps up to 3.0 (`Zoom::from_values`, `Zoom::apply`,
  `crates/splitty-client-core/src/zoom.rs`). A server that widens the zoom limit would store a level the
  window does not show. The current server's limit is the same range.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **A CLI in a pane of the desktop app no longer asks SSH questions** (found on 2026-11-13). A service asks
  its SSH questions through its clients (`ssh-prompts-v1`), and the fallback to `SPLITTY_ASKPASS_PROGRAM` is gone
  from `crates/splitty-remote/src/ssh.rs`, with the variable the app set for the processes it started. A
  `splitty` process that runs `ssh` itself, such as `splitty connect <host>` typed in a pane, has no askpass
  program and keeps `BatchMode=yes`: a host that needs a password, a passphrase or a host-key confirmation
  fails with the authentication hint where the app's question window appeared before. Connecting the host from
  the app asks as before. Letting such a CLI hand its questions to the service it runs under, or asking on its
  own terminal when it has one, would restore it.
- **The hint after a cancelled or refused SSH answer says Splitty never asks** (found on 2026-11-13). A host
  open that fails on authentication reports "Splitty logs in without prompts. Check that `ssh <host>` logs in
  with a key … without asking for a password." (`crates/splitty-server/src/hub/failure.rs`). That holds for a
  CLI without a question broker; a service that asked and got no answer, or a wrong one, shows the same hint.
- **A download keeps a name Windows reserves** (found on 2026-11-13). `download_name`
  (`crates/splitty-client-core/src/native_workspace/files.rs`) replaces the characters Windows refuses but
  keeps device names (`CON`, `NUL`, `COM1`, with or without an extension) and trailing dots and spaces; saving
  such an offered file fails on Windows with the system's error instead of under an adjusted name.
- **The native app does not adopt the login shell's `PATH`** (found on 2026-11-15 in `remove-tauri-shell`, RTS-3).
  Started from the Dock, the Finder or a Linux desktop launcher, the app has the launcher's `PATH` (macOS:
  launchd's `/usr/bin:/bin:/usr/sbin:/sbin`), and so has everything it starts without a shell: `ssh` with a
  `ProxyCommand` from the user's SSH configuration (such as `gcloud` from `/opt/homebrew/bin`) fails, and the
  embedded server's managed jobs miss the user's tools. Terminals are not affected; their login shells set their
  own. The earlier web app's shell took `PATH` from `$SHELL -l -i -c` at startup (at most 5 s, `PATH` only); that
  code (`login_path.rs`) is in the history of the `remove-tauri-shell` commit. The requirement `server-modes`,
  Desktop App Command Search Path, went with that shell; moving the adoption into the native app is a change of
  its own.

- **Two writers of one private file at the same time can publish each other's text.** `write_private_file`
  (`crates/splitty-core/src/config/mod.rs`) gives every writer of a file the same temporary name. One can rename
  what the other has written, so a save that reports an error can still leave its text, and one that reports
  success can lose it. Seen with two `KeybindingsFile` on one file, saved at the same moment. The daemon writes
  its state under a lock. A name of its own for each writer would do. Found on 2026-12-25 during
  `stream-agent-text`, older than that change.

- **Pictures of a scratchpad reach an agent as paths** (found on 2026-12-25). A picture that is pasted into the
  scratchpad becomes the path of its stored file. A message copied from there into a chat keeps the paths: the CLI
  gets no attachment, and the chat shows the paths, as it opens no file that a message names. Possible fix: when
  text with paths of Splitty's own stored pictures is pasted into the composer, attach these pictures and put their
  marks in the place of the paths.

- **"Load again" for a page that has never answered can fail on Windows** (seen on 2026-12-26 in CI, in one of
  several runs of `tests/web_view.rs` since 07bc6cef: "asked again"). The first request hangs, the page is asked
  for anew, the server would answer now, and nothing appears for 15 s. To find out: whether the second
  navigation reaches the server at all. The engine may let it wait for the first request for the same address,
  or the test may change the server's answer before the first request is through.

- A changed submodule appears as a file in the explorer's list of changed files (2026-12-31, `show-file-changes`).
  Choosing it says that the item is no longer a file or folder. The ordinary listing opens it. Impact: one more
  step to reach it. Next check: commit in a submodule, list the changed files of its parent and choose the row.
  The service could end such a path with a slash, as it does for an untracked repository.

- **An upload that ends with the service leaves its unfinished file** (2027-01-02, `transfer-files-in-explorer`). Every
  upload into a folder writes `.<16 digits>.splitty-upload` there first and removes it when it fails or is cancelled. A
  service that is killed, or a machine that loses its power, cannot. The explorer hides such files, so only another
  program shows them. Impact: space in a folder of the user. Possible fix: when an upload begins in a folder, remove
  what has this name there, belongs to the user and has not been written for a day.

- **In a folder with very many entries an upload does not ask about all files that are there** (2027-01-02,
  `transfer-files-in-explorer`). The look before it reads at most 20,000 entries below a dropped folder that is there
  already. A file beyond them is not part of the question. It is not replaced: it fails with "already there" and is
  named at the end. Possible fix: ask for the versions of exactly the files that are to be sent.

- **A large review is compared anew for every MiB of its patch** (2027-01-02, `compare-with-branch`, and as old as
  comparisons). The window reads a document in parts of 1 MiB, and for each of them the service runs Git again, since
  it keeps nothing between two parts. A review of 7.3 MB took 5 to 10 s to appear in a debug build. Impact: a wait
  with very large branches only. Next check: measure a release build. Possible fix: keep the last patch of a connection
  until its last part has been read.

- **A tracked file that cannot be read fails the whole comparison** (2027-01-02, `compare-with-branch`, and as old as
  comparisons). `git diff` ends with an error at a changed file of the index that the service may not read, such as
  one that a container has written as root. The review then says that Git failed and shows no other file, and a chat
  has no numbers. The marks in the explorer still work, and new files and folders that cannot be read are only named
  or counted. Check: commit a file, change it, take away the right to read it and open the review. Possible fix: ask
  for the changed names first, leave out with a pathspec what cannot be opened, and name it.

- **Two files whose names are no text can become one in a review** (2027-01-02, `compare-with-branch`). A link is
  deleted, a file is added beside it, and their names are not UTF-8 and differ in nothing but such bytes. The patch
  becomes text before it is read, so both headers are alike, and that looks like one file that has become of another
  kind (`Patch::parse` in `crates/splitty-core/src/mux/diff.rs`). The review then counts one file less than the
  summary and shows both parts under one name. Possible fix: have the service write such bytes the way Git quotes them.

- **Names that only Windows makes difficult for a transfer** (2027-01-02, `transfer-files-in-explorer`, measured on
  Windows). In `\\wsl.localhost` a `:` in a name arrives as U+F03A, and a file chosen there is uploaded with that
  character. Names that end in a dot or a space fail one by one with "It is no longer there", and a named pipe passes
  for a file, so that opening one could wait. A host's reserved name of full length, such as `con.` with 251 more
  characters, gets one too long and is refused. Impact: rare names, each of them told. Possible fix: turn the
  characters U+F001 to U+F07F of such a path back, and shorten a name that gets an underscore.

- **The unit tests of `splitty-client-core` do not compile on Windows** (2027-01-02, as on earlier versions). Some use
  the embedded service, which exists on Linux and macOS only, and `tempfile` is a test dependency only outside
  Windows. CI builds the app there, without these tests. So names, the walk over folders and the staging of downloads
  are tested on Linux alone, although Windows answers differently: a file that is to get the name of a folder is denied
  there. Possible fix: keep the tests with a service off Windows, add `tempfile`, and run `cargo test -p
  splitty-client-core --lib` in the job `native-windows`.

- **A new tab or split from an explorer starts where that was opened** (2027-01-02, `explorer-commands`). The service
  knows only the path that the explorer was opened with. In one that shows `docs` by now, *New Tab* and the splits start
  the shell in the folder above. *Open in terminal* takes the folder that is shown, and `TabInFolder` and
  `SplitInFolder` could do the same for these commands.

- **Files copied in a file manager cannot be pasted under X11** (2027-01-02, `transfer-files-in-explorer`). The
  clipboard of `vendor/gpui_platform_linux` reads `text/uri-list` under Wayland only, so the explorer and a terminal
  get the names as text. A drop and the dialog work. Possible fix: read the list in `x11/clipboard.rs` as well, with
  the parser of `wayland/clipboard.rs`, then try it with a file manager.

- **Only a release tests the server in the build that it ships** (2027-01-02). Hosts and WSL get a static musl build,
  and the tests run with it in `server-payloads.yml` alone, which starts with a tag, once a week or by hand. The pushes
  to `main` test the glibc build. An upload into a folder that cannot be listed left its unfinished file behind with musl
  only, and no check before the tag showed it. Possible fix: run `cargo test --release --target x86_64-unknown-linux-musl`
  for `splitty-core` and `splitty-server` in CI on pushes to `main`.

## Stale documentation

- **The acceptance scripts of the desktop app no longer find its control socket** (2027-01-01,
  `drawer-list-scrolls`). Eleven scripts in `scripts/testing/` (`gpui-screens.py`, `gpui-settings.py`,
  `gpui-workspace-fidelity.py` and others) look for `run/spike-*.sock`. Since the handoff of Screens the app binds
  `run/d/<instance>/c`, so each of them ends at "owned socket did not bind". Use one shared lookup for both, then
  run every script once: its calibrated points and its theme are as old. What they say about the wheel over a long
  list in the Drawer is up to date in `gpui-workspace-fidelity.py`, but was checked without it, in view tests and in
  the app on a virtual display.
- **`README.md` has no screenshots** (2026-11-15, `remove-browser-access`): the earlier ones showed the
  web client and went with it; captures of the desktop app are missing.
- **`terminal-sessions` has a contradictory profile-failure scenario** (found 2026-11-07 during
  `native-shell-profile-picker`): Session Creation Failure says a disabled/unavailable requested
  profile always fails, while Shell Program Selection and the current resolver correctly specify
  fallback to an available default. The native picker follows the resolver and reports the
  effective profile/fallback reason. Reconcile the older failure scenario separately; failure
  remains correct when no fallback can start.

- **`docs/protocol.ts` transport and flow text corrected (2026-11-15, `remove-browser-access`).**
  The header and sections 5–6 no longer claim a WebSocket handshake, single-attach flows,
  client-owned layout dispatch or token auth. Native text/binary framing is documented.
  Payload declarations outside the browser-removal list were deliberately retained: the older
  ownership, `lastClientId`, `set_screen_ownership` and `mux.connect` shapes and any mismatches
  with Rust types still need a separate wire-reference audit. Rust types remain authoritative.
- **Resolved by documentation rewrite (2026-11-15, `remove-browser-access`).** Historical `docs/architecture.md`: the CLI Flow section (lines 67-98) describes `/api/command` round-trips, `focus` and
  `switch-screen`, none of which the CLI uses or has.
- **`roadmap/01-multiplexer-backend.md`** marks ownership, attach/detach, `close`, `focus` and `switch-screen` as done.
- **`docs/protocol.ts`** (sessions): line 183 says `panelId`, the wire field is `paneId`; the legacy ownership payload remains
  (its lifetime comment was corrected on 2026-11-15 by `remove-browser-access`); line 426 lists `session.exited` as a session event, but only the
  notification engine sends it (the session end signal is `closed` with `exitCode`).
- **`roadmap/05-persistent-daemon.md`**: `daemon.json` holds no token any more (it has `socket`); the command is
  `splitty daemon …`, not `splitty-server daemon …`.
- **Config paths**: docs say `~/.config/splitty`, the code uses the platform config dir (different on macOS). This
  no longer affects a token rotation note: that note was removed with browser credentials
  (2026-11-15, `remove-browser-access`).
- **`docs/architecture.md:109`** and README.md:108 say the desktop app connects to a running daemon, which is only
  true on macOS/Linux.
- **README.md:20,51**: daemon sessions "survive restarts". They are respawned as new processes; scrollback is lost.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Code comments**: `main.rs:679-682` says a pane process cannot get the token (it can read the 0600 token file,
  as SECURITY.md's threat model states); `daemon/mod.rs:1-5,48-53` still say `daemon.json` holds the token;
  `frontend/src/lib/protocol/http.ts` has a garbled fragment in its header comment.

## Roadmap 106 (CLI Control)

106's agent-oriented job workflow is implemented (change `cli-control`). Its
behavior is recorded in `managed-jobs`, `cli`, `control-api` and the related main
specs. The obsolete `SPLITTY_PORT`/`SPLITTY_TOKEN` discovery is gone; deferred CLI
conveniences are listed in the roadmap, not treated as current guarantees.

## Untested guarantees

Specced behavior without test coverage, by capability. Good candidates for tests before the next change in
that area touches them.

- **workspace-model:** `move_pane` sizes (`resultingSizes`, `sourceResultingSizes`); successful `float_pane`/`dock_pane`/`move_float`; active-pane fallback
  in a stack; closing the last root pane; closing a floating pane; `newPaneIndex: 0`; `set_active_screen`;
  active-screen fallback on close.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **web frontend:** `RenderedDocument`'s fallback for engines without `adoptedStyleSheets` (the cleaned sheet
  serialized into a `<style>` of the shadow root and parsed again) has no test.
- **mux-protocol:** everything except the binary frame layout: welcome contents, heartbeat, malformed input,
  resync, `pane_spawned`/`op_failed`, nudge propagation and spawn-before-nudge ordering, `command` broadcast,
  disconnect, client reconnect.
- **control-api:** `/api/mux/op` success and rejection at the HTTP level, `/api/command`, `/api/mux/neighbor`,
  `/api/session/{id}/send`, response fields of `/api/mux/screens` and `/api/mux/status`, malformed bodies.
- **cli:** discovery order, no-server error and exit codes, implicit targeting, command output formats,
  `send-keys` escapes, the "already running" and stale-file daemon messages. The browser-command
  coverage gap is resolved by removal (2026-11-15, `remove-browser-access`); the hub
  end-to-end checks still require the SSH lab of `tests/remote_connect.rs`.
- **server-modes:** most of it: stale `daemon.json` handling, single instance, `state.json` save/load and
  persist-after-change, respawn with the same IDs, the desktop daemon-or-embedded fallback, the 3-second Windows
  shutdown. Covered: the two `--desktop-stdio` tests and the daemon lifecycle tests (`tests/daemon_lifecycle.rs`:
  start, readiness, `daemon.json` written and removed, missing control socket, startup failure, terminal hangup).
- **terminal-sessions:** real-PTY tests run in CI (`pty/session.rs`, `protocol/dispatcher.rs`): output capture
  without a client, replay and live stream lining up, a busy process, end of stream, `close`, re-attach, reconnect,
  two streams, failed exit status, one exit notification. Untested: environment on the `create` path,
  working-directory resolution, default size, title events, `resize`/`attach` errors, profile fallback,
  `SPLITTY_SCROLLBACK_SIZE`, closing an exited session.
- **remote-screens (saved forwards),** left when `remote-forwards-persistence` was archived (2026-10-28): `lastError`
  cleared by Forget or by a local-port change through PUT, its message and hint and that it carries no credential;
  `preference_limit` over HTTP; the preference order in-process; a PUT queued behind same-key work and the merged
  document of two concurrent PUTs; a failing PUT that edits a label or local port; an alternate port already busy at
  reservation; legacy POST/DELETE with unknown fields and a repeated POST of a forward on an alternate port; the
  router's DELETE status for an active saved rule; for restoration, one entry's SSH error beside others (the scripted
  connector fails globally), an unauthorized setup with saved rules, a PUT while the host is connected, saved port
  and rival listener untouched after a restore conflict, and that no timed retry follows; two requests racing for
  the 32nd slot; the refusal of forwards configured in the SSH configuration, end to end.
- **access-control:** browser authentication, origin, cookie, bootstrap, ticket and development-origin
  coverage gaps are resolved by removal (2026-11-15, `remove-browser-access`). The remaining
  surfaces still need their own coverage: owner/grant/keeper peer-UID checks, native endpoint
  identity, daemon startup output and hub setup outside the SSH lab. Removal alone proves none
  of these retained guarantees.
- **file-transfer:** the browser acceptance record below is historical after removal
  (2026-11-15, `remove-browser-access`); native file transfers still need their own acceptance.
  When archived (2026-10-29), checked end to end once by hand against a local `serve`
  in Chromium (Playwright, one-off: a 1.5 MiB drop, its sanitized name, mode and pasted path; `splitty download`
  saved and dismissed). Untested: the same through the hub to an SSH host, pasting files from the system
  clipboard, uploads over 10 MiB.
- **version skew** (noted 2026-11-12, narrowed by `version-skew-smoke-test` the same day):
  `tests/version_skew.rs` runs the last release's static Linux x86_64 `splitty` (fetched and checked against the
  release's `SHA256SUMS` by `scripts/testing/fetch-last-release.sh`) against the current build, in CI on Linux and
  in the release workflow before it publishes. In both directions it covers the CLI commands, `attach` and
  `daemon stop` of one build against the other's daemon, and the current native client through either build's
  `remote-bridge`; a keeper controlled without a daemon and adopted by the other build's daemon; the other build's
  CLI in a pane over its `SPLITTY_SOCK`, before and after the other build's daemon took over; and `state.json`
  (kept and ended sessions), `config.toml` and `daemon.json`. Each creates, attaches, resizes and re-attaches a
  session. Its first run (0.3.1 against 0.3.2) found the dropped settings under server-modes. Still untested across
  versions: the desktop window as a peer (the native app's client core, its capability fallbacks and layout ops) and
  any older client of a newer daemon beyond the `splitty` command; everything over SSH (the hub reading
  the other build's `remote-handshake`, installing or updating a host's daemon, `remote-migrate`); managed jobs,
  agent grants, viewer panes, annotations and scratchpads in `state.json`, and the other files below the
  configuration directory (templates, themes); the macOS and Windows (WSL) builds; versions older
  than the last release (run once by hand against 0.2.4 on 2026-11-12: passed). The pinned rollback smoke in
  `tests/daemon_lifecycle.rs` needs Bubblewrap and does not run in CI. A run shows only what differs between the
  two builds: 0.3.1 and 0.3.2 differ in the server code by two settings.
- **native app on Windows:** the startup failure of a machine without a WSL 2 distribution (`server-modes`,
  Desktop App Hosting On Windows, "Remote only") is covered by the unit test of the candidate selection in
  `crates/splitty-gpui/src/startup/wsl.rs` only; the dialog itself has not been checked on such a machine.

## Flaky tests

- During `find-in-pane` (2026-12-29), `manual_picker_and_watch_route_only_to_the_displayed_session`
  in `splitty-agent` observed only the ready history and missed the intermediate state in one full run.
  The same test binary passed three isolated repeats and the next workspace run passed the agent suite.
  Check whether the watch receiver can coalesce the two updates before the witness task runs.
- During `find-in-pane` (2026-12-29), the remote registry and daemon discovery tests failed under
  `umask 002` because the fixtures allowed group writes. Check the fixtures with both `002` and `077`
  and create private files and directories explicitly. Preserve the production permission checks.

- `a_message_that_waits_can_go_out_now` in `splitty-gpui` (`workspace/command_tests.rs`) failed once in a full run
  beside another build (2027-01-02, `release-check`): the message still showed as waiting after it was sent. It passed
  three times alone and in the next full run. Check whether the test awaits the answer to the send before it looks.
- `managed_jobs_restore_as_interrupted_without_replaying_commands` in `splitty-server` (`tests/daemon_lifecycle.rs`)
  failed once while the computer was short of memory and swapped (2027-01-01): the second daemon did not report
  ready within its ten seconds. Its first line came three seconds after the first daemon had ended, and none followed
  "restoring workspace state". It passed eight times alone at a load of 50, in 8.5 s each.
- `owned_native_child_pipes_end_only_their_embedded_sessions` in `splitty-server` (`tests/daemon_lifecycle.rs`)
  failed once in a full run at a load of 20 (2027-01-01): one of its ten embedded backends was not ready within the
  five seconds that the test allows. The whole target passed right after that, and the test four times alone.
- `protocol::dispatcher::tests::the_probe_is_not_forwarded_and_its_answer_goes_first` in `splitty-core` ran into
  its five seconds once in a full run under load (2026-12-31). It passed three times alone, in 2.4 s each.
- `jobs::tests::launch_survives_cancelled_caller_and_retries_join_one_attempt` in `splitty-server` failed once in a
  full run under load (2026-12-25): the job counted as exited, and its logs did not have its output yet. It did not
  fail in 136 repeats, 96 of them eight at a time. Not investigated.
- **Fixed (2027-01-02): tests of `splitty-server` found a port or a socket in use that they had just closed.** A
  program that a parallel test starts has a copy of every listener until it runs, and the tests of Git start many.
  Beside those the tests of `host::relay` failed in 9 of 43 runs. They now take their ports without listening on
  them, and `hub::testing::freed` also waits for the copies of its own listener.
- **Fixed (2027-01-01): two test runs of `splitty-server` at once took each other's ports.** `free_port` handed out
  the same ones from 20000 on in every process. Each process now starts at a place of its own in the range.
- An attachment in the process tests of `splitty-server` ended with status 1 after `Ctrl+\` twice in a full run
  under load (2026-12-24 and 2027-01-01), after it had shown the replay and passed the input on. The test of then is
  gone; those in `tests/desktop_service.rs` attach the same way. It passed fifteen times alone.
- `keeper::process::tests::input_is_answered_and_an_exit_waits_for_nothing_but_its_acknowledgement` in
  `splitty-core` failed once under load (2026-12-24) and passed 112 times after that. It collects frames up to
  `OutputEnded` and expects the `InputResult` among them. The program exits right after it read the input, so the
  answer can come after the end of the output; nothing promises their order. Let the test wait for both.
- `control::tests::managed_jobs::managed_jobs_routes_enforce_transport_scope_and_payload_bounds` read
  the logs of a finished job before its last line once under load (2026-12-23). Passed eight times alone.
- **2026-12-20, `unified-desktop-start`.** One parallel Linux workspace run
  failed in `agent_cli_is_discoverable_in_packaged_sessions_and_exec_clients`
  before the packaged daemon started. Executing the freshly copied test CLI
  returned `ETXTBSY`. Three focused runs passed unchanged. The same again under
  load on 2026-12-26. A test that starts a process at that moment may pass on the
  file that is still open for writing. Repeat the
  `daemon_lifecycle` target through Cargo with five test threads and trace
  open file descriptors around the copy and exec if this recurs. Direct
  invocation of the test binary outside Cargo can instead start the zsh
  first-run wizard in an empty test home without the development shell integration.

- **2026-12-19, `desktop-screen-handoff`.** Two early `screen_handoff` runs through
  `wsl.exe` exceeded the five-second handshake deadline on start or resume. Later
  runs passed. The first Windows workspace smoke during `browse-viewer-folders`
  (2026-12-30) also timed out. The same binaries passed after explicit WSL startup,
  as did the final demo with startup in the launcher. The cause remains unconfirmed.
  Compare cold and warm runs with
  `SPLITTY_TEST_WSL_LAUNCHER=1` and measure time to the first native frame.
  During `unified-desktop-start` on 2026-12-20 two additional WSL launcher
  starts timed out. A separate `wsl.exe` echo took 14.7 seconds, then 0.22 and
  0.23 seconds. Both tests passed unchanged on retry. All six process tests
  also passed through WSL with the packaged helper.
  On 2026-12-20 the extra WSL run during `agent-keyboard-shortcuts` also saw
  two nonzero exits after a successful broker attachment, shell round trip and
  detach key. The full five-test WSL rerun passed unchanged. Capture the CLI's
  final PTY diagnostic on failure to distinguish this from a start timeout.
  In a separate Linux workspace run, `exhaust_listener` observed readiness
  before the descriptor limit was restored. Three standalone runs passed.
  Check for a readable error or EOF versus a valid response during the limit.

- Seen on 2026-11-22 in a local full run on Fedora: `the_hub_relays_a_host_through_real_ssh`
  (`crates/splitty-server/tests/remote_connect.rs`) fails with "SSH terminal ended before" the pick list of
  `splitty attach`, every time and also on the commit before the change that was being checked. Its remote
  command runs under `script -qefc`, and `script` was not installed (Fedora ships it in `util-linux-script`,
  apart from `util-linux`). The test does not check for the program and fails instead of saying what is missing;
  not changed.
- Seen on 2026-11-21 in CI on `main`, in the macOS job, in two attempts of one run, for a commit that changed a
  test of another crate only: `pty::session::tests::managed_input_backpressure_does_not_block_revocation_or_stop`
  (`splitty-core`) failed at its `stop` with "killpg owned leader group … with SIGTERM: EPERM". A stop signals
  the leader first and its group after it. Darwin leaves a process that is exiting out of `killpg` and answers
  EPERM when nobody is left to signal; `group_has_only_exited_leader` (`pty/lifecycle.rs`) accepted that only when
  the leader's exit was already to be seen, which it need not be right after the signal that ends it. It now
  gives that exit up to 100 ms to show and still refuses a leader that outlives the signal and a group with
  another member. **Fixed (2026-11-21).** The macOS test
  `darwin_refuses_no_stop_while_the_signalled_leader_is_still_on_its_way_out` signals 200 leaders and then their
  groups; in CI without the change it failed in round 29 with the group signal refused and the leader's exit not
  to be seen yet, and the session test failed in the same run, a third time in a row. With the change both pass.
  The entry of 2026-11-14 on `managed_stop_escalates_and_retains_final_output` below is the same answer for
  SIGKILL.
- Seen on 2026-11-21 in CI on `main`, once, in `splitty-client-core`:
  `native_workspace::source::tests::an_untouched_window_that_attaches_again_leaves_the_size_to_the_client_in_use`
  read a PTY size of 50x20 from the shell where it expects 50x30, right after the command that takes the size
  over. The test asked the shell at once, and the size the server decides reaches the PTY some time after that
  command. It did not fail in 25 repeats alone nor in 40 under full processor load, so the cause is read from the
  test, not reproduced. The three size checks that follow a presence change in that test and in
  `a_hidden_window_is_idle_and_the_other_clients_size_applies` now ask again until the size has settled
  (`stty_settled`). In six local runs of the crate's suite one failed in another test,
  `native_workspace::hub_tests::pending_failed_hub_read_does_not_block_settings_or_terminal_output`, which the
  entry on the native workspace tests below already lists as still seen; not investigated.
- **Fixed (2027-01-01): `a_login_on_the_computer_uses_the_screens_of_the_open_app`**
  (`crates/splitty-server/tests/desktop_service.rs`) failed in 28 of 200 runs of its own. It expected a clean end
  of a bridge whose device leaves while there is still output, as in the next entry, and now accepts both ends; 200
  runs passed.
- **Fixed (2026-11-21): the bridge's real SSH test expected a clean end of a bridge it cut off.** Seen in CI on
  `main`, twice in a row, and in 5 of 25 repeats in the SSH lab (9 of 30 at an earlier commit):
  `the_bridge_carries_native_frames_through_real_ssh` (`crates/splitty-server/tests/remote_connect.rs`) found the
  bridge's `ssh` ended with status 1. Finishing a bridge closes both directions at once; when the host's
  `splitty remote-bridge` finds its output closed before it reads the end of its input, with a frame of the
  daemon still to deliver, it ends with "Broken pipe" as its own failure, which is what
  `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` requires of a broken output. The
  test now accepts both ends of a bridge that ended by itself and still rejects a forced end and a failure of
  `ssh`. A bridge the hub finishes can therefore end with status 1 on the host; nothing reads that status.
- Seen on 2026-11-20 in a local full run under load, in `splitty-server`:
  `an_exit_while_no_daemon_runs_reaches_the_next_daemon` (`tests/daemon_lifecycle.rs`) gave up waiting for "the
  final output and the exit code". The test file alone then passed all 42 tests, and three repeats of the test
  passed. Seen again on 2026-12-24 with every processor busy, in 1 of 25 repeats, and on 2026-12-25 in a full run,
  after which six repeats passed. Not investigated.
- **Fixed (2027-01-01): tests that expect a port to be free at once failed beside tests that start programs.** They
  failed CI on `main` twice (`a_failed_forward_is_answered_with_its_code_and_hint`,
  `a_forward_whose_ssh_ends_is_rebuilt_on_its_port`) and about every third local run under load. A program that another
  test starts holds a copy of every listener until it runs, also of the one with which `free_port` tried a port.
  `free_port` now asks by a connection, and the tests wait for a released port (`freed` in `hub/testing.rs`, and in
  `splitty-remote` the tests of the reservation and of exact ports). Eight runs of the server's suite, two at a time,
  had no failure of a port.
- Seen on 2027-01-01 in one of those eight runs, under load:
  `control::tests::pane_state::a_program_keeps_its_title_when_its_session_is_taken_over` (`splitty-server`) found
  another title than it expected. Not investigated. In six more runs
  `client_session::viewer::tests::changes_since_the_last_commit_cover_a_file_and_its_folder` failed once, and in CI
  `folder_tabs_and_terminal_stay_in_the_same_group_and_service` (`splitty-client-core`) found no changed file. For the
  second that was a defect of the product, fixed the same day, and it may have been for the first: an edit of equal
  length in the second of the last commit was not shown, because the private copy of the index was newer than the edit.
- Seen on 2026-12-25 in one full run under load: `local_screens_keep_live_sessions_through_switch_rename_close_and_reopen`
  (`splitty-client-core`) waited too long for the workspace ("workspace condition before timeout"). Three runs of it
  alone and two of the crate's whole suite passed. Not investigated.
- Seen on 2026-12-25 under heavy load: `a_page_asks_a_server_that_does_not_answer_again` (`splitty-gpui`, view tests).
  A draw could take longer than the first one-second wait. The page retry timer now uses the GPUI executor
  clock so that only simulated time passes in view tests (`browse-viewer-folders`, 2026-12-30).
- Seen on 2026-12-27 on a machine with a load of 50 on its processors: three view tests of the pictures in a viewer pane
  (`workspace::viewer::pictures::tests`, `splitty-gpui`) and
  `ports_slow_start_keeps_terminal_host_writes_and_passive_reads_responsive` (`splitty-client-core`, "Ports worker
  deadline"). Three runs of them alone passed. A day later, under the same load,
  `pending_failed_hub_read_does_not_block_settings_or_terminal_output` (`splitty-client-core`) ran out of the five
  seconds that it gives a shell; four runs alone took two to three.
  On 2026-12-30, `few_pictures_stay_in_memory` and `automatic_start_needs_current_trust_even_for_inline_scripts`
  also failed in isolation. After a slow draw a two-second poll overtook the expected prefetch or verification
  request. Viewer reads, asset retry and settling now share the GPUI executor clock (`browse-viewer-folders`).
- Seen on 2026-12-31 at a load of 20 to 30 on 16 processors, in `splitty-client-core`: in five of eight runs of
  the whole suite, one to three tests with a real shell or service ran out of their time, mostly different ones. In a full
  run: `floating_tabs_move_and_dock_into_empty_root_keep_live_sessions_and_profile` and
  `windows_share_one_connection_and_a_moved_screen_stays_attached`. In three runs of two versions side by side, four
  failures in each version: `pending_failed_hub_read_does_not_block_settings_or_terminal_output` (four of the eight),
  `passive_directory_refresh_keeps_local_worker_and_cleanup_independent`,
  `maximized_projection_withdraws_only_hidden_size_claim_and_restores_measured_size`,
  `host_metadata_refresh_leaves_a_pane_of_unchanged_size_alone` and
  `worker_restores_background_output_without_a_size_change`. It looks like waiting in vain and not like slowness:
  `pending_failed_…` takes about two seconds or the whole five that it has for the output of what it typed right after
  the attachment. The two of the full run and this one then passed 120 times without the rest of the suite. Not
  investigated. To see it, run the suite twice at the same time with six threads each.
  On 2027-01-01, in a full run at a load of 30 to 40, `host_layout_refresh_leaves_a_pane_of_unchanged_size_alone`,
  `host_metadata_refresh_keeps_the_size_report_of_a_shown_pane` and
  `folder_tabs_and_terminal_stay_in_the_same_group_and_service` ran out of time too; five runs of the three without the
  rest of the suite passed.
- Seen on 2027-01-01 at a load of 50 to 60 on 16 processors, in `splitty-gpui`: four of 716 view tests ran out of their
  time, all in `workspace::voice::tests` (`a_message_goes_to_no_other_conversation`,
  `a_message_that_changes_without_a_key_is_not_sent_either`, `a_message_waits_for_its_words` and
  `a_second_dictation_waits_for_the_text_of_the_first`). Without the rest of the suite they passed at the same load.
- Seen on 2026-11-20 in local full runs under load, one test per run, in `splitty-remote`:
  `tunnel::reverse::tests::failed_setup_preserves_ssh_diagnostics_after_cleanup` (the error lost its SSH
  classification) and `tunnel::forward::tests::exact_ports_refuse_both_loopback_families`. Two of three
  repeated runs of the crate passed all 151 tests. On 2026-12-19 during `agent-session-view`
  verification, the reverse test again lost the SSH classification (the test program could
  not start, reporting entity not found). It passed alone and the same test binary passed
  all 152 tests with four threads.
  On 2026-12-31 it failed the same way in a full run at a load of 40 and passed in the next one.
  There `control::tests::automatic_and_explicit_requests_keep_saved_ports_and_remember_nothing`
  and `a_forward_whose_ssh_ends_is_rebuilt_on_its_port` failed. All 437 server tests passed with six threads.
  On 2026-12-20 during `polish-agent-conversations`, the reverse test again
  reported a missing executable. Five isolated retries, all 152 tests in
  sequence and the subsequent four-thread workspace run of this crate passed.
  The cause of the reverse test was a defect of the product, fixed on 2027-01-01: an `ssh` that had ended
  before its process was looked up counted as not started, without the reason that it gave.
- Seen on 2026-11-14 in CI on `main` for the v0.4.3 version commit, in the Rust tests job, one in each of two
  attempts; neither is investigated:
  `native_workspace::ssh_prompts::tests::a_question_of_the_local_service_reaches_the_window_and_its_answer_the_helper`
  (`splitty-client-core`) waited ten seconds for the worker's question list ("question update: Elapsed"), and
  `hub::reverse::tests::stop_pauses_a_saved_rule_and_forget_keeps_the_forward` (`splitty-server`) could not
  bind the shared port right after `stop` ("the host's port is free"). The release run of the same commit
  passed both.
- Seen on 2026-11-14 in CI on `main` for the v0.4.1 version commit, in the macOS job:
  `pty::session::tests::managed_stop_escalates_and_retains_final_output` (`splitty-core`), where the first of two
  stops at once failed with "killpg owned leader group … with SIGKILL: EPERM". Darwin answers `killpg` with
  EPERM once the leader is a zombie; `group_has_only_exited_leader` (`pty/lifecycle.rs`) accepts that only for a
  complete, sole-leader group. Seen again on 2026-12-24. The likely cause is a child of the leader that had just
  ended and was still listed in the group. The check now gives the whole group up to 100 ms to empty.
- **Fixed (2026-11-14): the role-catalog test compared another test's SSH question.** Seen once, in the static
  release build (`framed_native_welcomes_before_replies_and_enforces_the_fixed_role_catalog`,
  `crates/splitty-server/src/http/tests/conformance.rs`): its snapshot of the local management state read
  `ssh.prompts.get`, the process's questions, while the test beside it had one waiting. The snapshot leaves the
  questions out.
- **Fixed (2026-11-13): the askpass change-feed test read another test's notification.** Seen once, in the
  release run of v0.4.0 (`askpass::tests::publishing_and_settling_a_question_move_the_change_feed`,
  `crates/splitty-remote/src/askpass.rs`): the change feed is the process's, so a question of a parallel test
  moved it before this test's own question was listed, and the test took a question id from an empty list. It
  now waits for its broker's list first. A process has one broker outside tests.
- **Resolved by removal (2026-11-15, `remove-browser-access`).** Historical: **Fixed (2026-11-13): the `--open` smoke test read the launcher's file before it was written.** Seen once, in
  the release run of v0.4.0 (`explicit_serve_open_and_token_options_stay_gateway_local`,
  `crates/splitty-server/tests/http_surface.rs`): the test waited for the file the fake browser launcher appends
  the URL to and read it as soon as it existed; the shell's redirect creates the file before `printf` writes, so
  the test compared an empty text. It now waits for the complete line.
- **Fixed (2026-11-13): the keeper adoption test read the status record before it was applied.** Seen twice on
  2026-11-13 in full runs (`keeper::client::tests::released_keepers_are_adopted_with_their_output_and_process`,
  `splitty-core`, "the record rebuilt from the replay"): a chunk of output is in the scrollback before its status
  reports are applied (`Output::record_locked`, `crates/splitty-core/src/pty/session.rs`), and the test read the
  record as soon as the scrollback showed the replay. It now waits for the record.
- **Ending a native bridge can report a broken pipe** (seen 2026-11-12 in the release runs of v0.3.5 and v0.3.6;
  on two CPU cores in most runs, also at the commit that added the test, rarely on more): in
  `tests/version_skew.rs`, `the_clients_of_one_build_use_the_daemon_of_the_other` sends `detach` and finishes its
  `splitty_remote::bridge::NativeBridge`. Either the client's transport result or the `remote-bridge` process
  (exit status, stderr `Broken pipe (os error 32)`) then reports the closed pipe, with either build's bridge. The
  test accepts both. Not investigated: which side closes first, whether a client can lose its last frame that
  way, and whether the bridge should end successfully when its client is gone.
  On 2026-12-20 during `agent-keyboard-shortcuts` the Linux workspace run saw
  the same diagnostic at the bridge exit assertion in
  `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions`
  after a successful status reply. Three isolated reruns passed. Trace both
  transport shutdowns under concurrent test load.
  On 2027-01-01 it failed in 1 of 11 runs of its own, without other load: after the complete reply
  `Peer::finish` reported the `Broken pipe (os error 32)` of a write. Compare it with the end of an API stream
  below (`saved_forwards_restore_lazily_after_real_hub_restart_and_forget_stays_live`).
- **`splitty-client-core`'s native workspace tests fail now and then when the module runs in parallel** (seen
  2026-11-12 under WSL 2, at `47f7e95` and later; each passes alone): one to three of
  `native_workspace::close_tests::worker_maximize_filters_stale_visibility_and_size_reports_without_losing_output`
  (assertion at `native_workspace.rs:1978`, a window opened from another source),
  `close_tests::appearance_worker_failure_keeps_output_and_recovers_from_local_service`,
  `hub_tests::passive_directory_refresh_keeps_local_worker_and_cleanup_independent`,
  `hub_tests::pending_failed_hub_read_does_not_block_settings_or_terminal_output` and
  `ports_tests::ports_slow_start_keeps_terminal_host_writes_and_passive_reads_responsive` ("Ports worker deadline:
  Elapsed") fail in most runs of `cargo test -p splitty-client-core --lib native_workspace`, also with every
  inherited `SPLITTY_*` variable removed. **Mostly fixed (2026-11-13):** the crate's test services shared the
  process-wide stream admission of `splitty_transport::admission` (16 concurrent openings, 128 streams); a native
  workspace test alone holds up to 13 streams and 8 openings, so parallel tests exhausted it, and the rejected
  stream reported "transport byte budget exhausted" (admission reuses the byte budget's error). Every service and
  connector in the crate's unit tests now has its own admission and byte budget (`Connector::isolated()`);
  production connectors keep the process-wide limits. No permit outlived its test. Still seen afterwards, in 3 of
  10 full runs: `worker_maximize_filters_stale_visibility_and_size_reports_without_losing_output` (same assertion)
  and once `pending_failed_hub_read_does_not_block_settings_or_terminal_output` (deadline); not investigated.
  Seen again on 2026-11-14 in the static release build: both in one of 12 runs of the crate's unit tests, and
  `workspace::catalog::tests::service::maximized_projection_withdraws_only_hidden_size_claim_and_restores_measured_size`
  once in three workspace runs (no event within the 10 s of `Window::next`). Not investigated; one candidate is
  that the maximize tests let two clients claim a terminal's size without fixing the order in which the service
  reads them.
- **Fixed (2026-11-12): `splitty-remote`'s SSH option tests depended on the environment.** `askpass_program()` in
  `crates/splitty-remote/src/ssh.rs` falls back to `SPLITTY_ASKPASS_PROGRAM`, which the desktop app sets for the
  processes it starts, its terminal panes included; run from such a pane, four tests saw `BatchMode=no` and failed.
  The crate's tests no longer read the variable.
- **Fixed (2026-11-06): fixture ports and the instance lock in `splitty-server`'s tests.** Seen since 2026-10-31
  in full runs under load, and in the release run of v0.2.1
  (`hub::forwards::tests::stop_during_rebuild_waits_for_setup_and_port_release`); each passed alone. The tests
  of `http`, `hub::forwards` and `hub::reverse` had fixed ports (41001–41033) or ports the kernel handed out for
  port 0, and a port one test had just freed went to a parallel test before the first bound it again. They now
  take ports from one pool in `hub::testing::free_port` (from 20000 on, outside the kernel's automatic range,
  each port once), `host::relay`'s tests from a pool of their own (from 30000 on). Separately,
  `native::endpoint::tests::private_modes_both_peer_checks_and_instance_lock_are_mandatory` took the instance
  lock again right after dropping it, while a descriptor copy from a parallel test's fork could still hold the
  `flock` until its `exec`; it now waits up to 5 s for the lock, as the inheritance test already did. 20 runs of
  the full `splitty-server` unit tests passed in a row afterwards (before: about 1 failure in 8). The
  `splitty-remote` test listed here before, `forwards_take_the_asked_port_or_any_free_one`, no longer exists;
  the tunnel tests hold their port reservations.
- **Fixed (2026-11-14): the static server could crash when two terminals started at once.** Seen since v0.1.29
  as a SIGSEGV of the `splitty-core` unit tests for `x86_64-unknown-linux-musl` in release mode (the payload job
  of the release workflow), in about 1 of 15 runs, never with the glibc target; the release runs of v0.1.30 and
  v0.4.0 needed reruns. `portable-pty` looks up the user's shell and home directory with `getpwuid` whenever it
  builds or starts a command, whatever the environment says. `getpwuid` answers from one buffer of the C
  library, and musl grows that buffer without a lock, so two lookups at once corrupt it. The servers for WSL and
  for hosts are the same static build: two terminals starting at the same moment (a template with several panes,
  a restore) could end the server. One lock in `crates/splitty-core/src/pty/terminal.rs` now covers every
  command built or started; the unit test `commands_are_built_from_many_threads_at_once` ends the test process in
  the static build without it.
- Seen on 2026-11-07 in CI on `main`, each passing on the next commit without a related change:
  `daemon_lifecycle::remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` in the
  macOS job (`status.success()` at its bridge process), and
  `http::tests::a_forward_whose_ssh_ends_is_rebuilt_on_its_port` in "Rust tests". Locally,
  `remote_connect::the_hub_forwards_a_port_a_host_pane_listens_on` failed once in a full workspace run and passed
  alone. Not yet investigated.
- Seen on 2026-11-12 in CI on `main` for the v0.3.0 version commit, both passing in a rerun of the same commit:
  `native_workspace::close_tests::appearance_worker_failure_keeps_output_and_recovers_from_local_service` in
  "Rust tests" (`splitty-client-core`; no update within the 10 s of `next_update`), and
  `pty::session::tests::managed_input_backpressure_does_not_block_revocation_or_stop` in the macOS job
  (`splitty-core`, an assertion after the write loop that must see backpressure within 1 s). Both depend on
  wall-clock limits on a loaded runner. Not yet investigated. On 2026-12-25 six copies of the
  `splitty-client-core` tests at once each lost up to 13 tests that attach to a real service in this way, most of
  them in `native_workspace::source::tests`. Alone, 11 runs in a row passed.
  On 2026-12-28 one workspace run on a loaded machine lost four in the same way, among them
  `source::tests::a_flood_of_output_does_not_cost_the_connection` and
  `zoom_tests::persisted_zoom_keeps_input_alive_and_owned_shutdown_joins` (no update within 15 s). The four
  passed three times in a run of their own.
  In another run that day `the_hub_waits_for_real_ssh_bind_after_the_pre_auth_gate` (`splitty-server`,
  `tests/remote_connect.rs`) still saw a listener right after its forward had ended ("owned listener is
  released"). It passed eight times alone and in three runs of the whole file; the cause is not known.
- Seen on 2027-01-01 in one of three full runs with six threads, in `splitty-server` (`tests/remote_connect.rs`):
  `the_hub_updates_a_host_daemon_of_another_version` and `the_hub_waits_for_real_ssh_bind_after_the_pre_auth_gate`
  ended before their first connection, because the backend was not ready in time ("native backend preparation timed
  out"). Five runs of the whole file over real SSH passed right after that.
- Seen on 2027-01-01 in CI on `main`, in `splitty-server` (`tests/remote_connect.rs`):
  `saved_forwards_restore_lazily_after_real_hub_restart_and_forget_stays_live` ended an API stream with `BrokenPipe`
  after its complete answer. The service can end the stream before the receipt for the answer is written, and
  `Peer::finish` (`splitty-transport/src/peer.rs`) reports that write as a failure. The test accepts it now. The app
  looks at this result when it closes its streams, so a clean end can count as a failed one; nothing is lost. To
  check: end a stream from the other side right after its last answer. A write that fails only because of that end
  should count as the end.
- Seen on 2026-12-25 during `stream-agent-text` in repeated runs of `daemon_lifecycle` with every processor busy:
  `owned_native_child_pipes_end_only_their_embedded_sessions` found another `state.json` than before, twice in
  66 runs, and never in 24 runs without the change. The daemon of the test samples its shell every half second,
  and the snapshot waits for three of the values only. Seen again on 2026-12-29 during `smooth-agent-chat`.
  The two snapshots differed only in one screen revision, which advanced from 3 to 5. All other fields
  were equal. Compare revision changes from the daemon's shell observations with the sampling points
  before and after the embedded helpers.
  `remote_bridge_relays_native_bytes_and_detaches_without_ending_host_sessions` failed at `status.success()` with
  and without the change, as noted above.
