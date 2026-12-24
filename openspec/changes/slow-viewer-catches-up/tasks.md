# Tasks

## 1. Transport (`crates/splitty-transport`)

- [x] 1.1 A connection counts what is underway until its receipt (`budget::Underway`), `Context::room` waits for it, and `Sender::offer` refuses without closing.
- [x] 1.2 Unit (`queue.rs`): room by frames and by bytes, room of a closed connection, an offer to a full queue and beyond half of the allowance, a connection that keeps pace beside others that stand still. Unit (`peer.rs`): a frame takes room until the other end has consumed it.

## 2. Terminals (`crates/splitty-core`)

- [x] 2.1 A viewer whose queue refuses a record is behind and catches up with a snapshot, or with the recent output where there is none (`pty/session.rs`).
- [x] 2.2 The forwarding task waits for room, replaces what was left out and sends the last state before the end (`protocol/dispatcher.rs`). `terminal.snapshot` says `skipped`.
- [x] 2.3 Unit (`pty/session.rs`): a viewer that falls behind gets the state that a new viewer gets, another one gets every record, a synchronized update, an image, the end of the session.
- [x] 2.4 In-process with a real PTY (`protocol/dispatcher.rs`): nothing is sent without room for longer than a stream waits for the rest of the output, and the last state precedes `closed`.
- [x] 2.5 The task that forwards a terminal's output sends its first state. In-process with a real PTY (`protocol/dispatcher.rs`): without room, an attach, input and a second attach are handled at once, the replaced snapshot is ended, and a terminal that was idle until then waits as well.
- [x] 2.6 Where there is no snapshot, only the end of the output is read, and it starts concealed where its beginning was. Unit (`pty/session.rs`, `pty/modes.rs`): a scrollback larger than the allowance, every way in which concealment begins and ends.

## 3. Relays (`crates/splitty-server`)

- [x] 3.1 Both relays to an SSH host take from the host only while the window has room.
- [x] 3.2 In-process (`hub/native.rs`): a window that takes nothing while more than 1024 messages arrive keeps its stream and then gets all of them.

## 4. Window (`crates/splitty-client-core`, `crates/splitty-gpui`)

- [x] 4.1 A replacement after a gap waits until the user is done with what is shown, and follows output and sizes meanwhile.
- [x] 4.2 In-process with the embedded service and a real PTY (`native_workspace/source.rs`): a window that takes nothing for a second during a flood keeps its connection and gets the current state. This test failed before.
- [x] 4.3 In-process (`terminal.rs`): the view stays scrolled back, live output reaches the replacement, which alone answers the program, and the end of the view shows it.
- [x] 4.4 Unit (`connection.rs`): the late end of a snapshot of an earlier stream does not end the connection.

## 5. Documentation and trial

- [x] 5.1 `docs/architecture.md`, `docs/protocol.ts`, `openspec/open-decisions.md`.
- [x] 5.2 Trial in the real window on Windows with a release build, 2026-12-24.
  - `yes` as the first command of a new window: five of five windows keep their service. Before, six of nine lost it within two seconds.
  - The process that carries the link stands still for 40 s while `yes` runs: service and terminal are there afterwards, and the memory of the service stays at 26 MB.
  - Ctrl+C during the flood: the prompt is there after 0.3 s.
  - `cat` of 50 MB in 650,000 lines takes 0.9 s. The last lines are complete and the scrollback before them has no gap.
  - Reading back during a flood: the view stays as long as its lines are in the scrollback of the window (4000 lines), and Ctrl+C shows the current end.
- [x] 5.3 Trial on Linux with an SSH host, 2026-12-24: `seq 999999999` in a terminal of the host.
  - Host and app of this change: the output runs on and the connection stays. Before, it ended and came back about every second. An older host still does this, because the queue that fills up is its own.
  - A link of 1 MB/s with a delay of 20 ms: the connection stays, and the prompt after Ctrl+C is right. It appears after 5 s, see the backlog.

## 6. Completion

- [ ] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [ ] 6.2 Full check before merge as listed in AGENTS.md: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
