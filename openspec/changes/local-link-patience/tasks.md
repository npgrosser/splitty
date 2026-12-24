# Tasks

## 1. The link

- [x] 1.1 `queue::Context` knows whether a link stays on one machine and gives its deadlines accordingly. The read and write loops, the frame reader and the relays of streams ask it.
- [x] 1.2 Both ends of the link between the desktop app and its service use it, for the carrier and for each stream. The connection from the service to an SSH host does not.
- [x] 1.3 A stream whose end the service does not confirm keeps its own capacity. It ends the link only when the app ends. Everything still open then has five seconds together (`Owner::end_soon`).
- [x] 1.4 The close of a pane or Screen that the service has yet to confirm does not keep the last window open.

## 2. Tests

- [x] 2.1 Unit (`splitty-transport`, `peer.rs`): a peer that stands still for ten minutes with a full pipe, half a frame under way and a machine that slept. Nothing is lost, and an end that goes is noticed.
- [x] 2.2 In-process (`native/helper/owner.rs`): the real end of the service, with a link that is halted for ten minutes. The desktop and its stream stay, and a request is answered afterwards. Without the patience of the carrier or of a stream the test fails.
- [x] 2.3 In-process (`splitty-remote`, extend `embedded_owner_cleanup_outlives_the_ordinary_relay_grace` and `host_open_carries_only_its_explicit_update_and_keeps_cancellation_owned`): the app's end of the carrier and of a stream has no deadline, an ordinary bridge has.
- [x] 2.4 In-process (`splitty-remote`, extend `missing_stream_cleanup_ends_the_helper_only_with_the_app`): ten minutes without a confirmation leave the link alone, a stream that never began fails after ten seconds, and an app that ends gives up after five.
- [x] 2.5 In-process (extend `quit_closes_the_window_after_its_assessment` in `splitty-gpui` and `connection_loss_rejects_pending_close_once_with_original_owner_and_request` in `splitty-client-core`): the last window closes although the close of a Screen is not confirmed. A user who stays after all learns which tabs stayed open.
- [x] 2.6 `docs/architecture.md`, `openspec/open-decisions.md`.
- [x] 2.7 Trial in the real window on Windows with a release build and a Screen that is not kept, 2026-12-24.
  - The WSL side stands still for 50 s: four agents and all terminals go on, and nothing changes in the window. Before, the service ended them after about 20 s.
  - The list of ports is refreshed meanwhile and waits for 14 s: the service is still there, and the list appears once it goes on.
  - The window is closed while the service stands still: the question comes after the 5 s that an assessment may take, and the app is gone 8 s after the answer. The service ends its processes when it goes on. Again after the review, with a terminal that prints without end: gone within 10 s.
- [x] 2.8 Unit with a helper process (`owned_service.rs`): the service accepts the first stream of the app and is silent from then on. The app ends at once. Without the fix the test does not end.
- [x] 2.9 In-process (`splitty-gpui`, extend `quit_closes_the_window_after_its_assessment`): a quit that was confirmed while the service started counts when the start fails.
- [x] 2.10 Trial on Linux with a relay that passes the first bytes of the service and then falls silent, at eleven points from the first byte to an open terminal: the app is gone 5 to 8 s after the user has decided, and no process is left.

## 3. Completion

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - First review: GPT-6.3 Astra, high, read-only, revision `d7afca24`. It ran 17 tests of the changed code and probed how the end of a pipe travels through a stopped process.
  - Fixed: a request without an answer ended the link (1). A close that was never confirmed kept the window open (3). The tests did not cover either (5). The requirements contradicted each other (6).
  - Moved to `slow-viewer-catches-up`: output that fills a queue while the link stands still (2).
  - Accepted: a stopped relay whose app has crashed keeps the service until it runs again (4), see the decisions in the proposal.
  - Recheck with the flood fix, revisions `abefcb2f` and `001dc92f`: a first stream that never became ready kept the app from ending, at first for good, then for the ten minutes of its preparation. A quit could take longer than ten seconds, and a cancelled one forgot which tabs were still to close. All fixed.
- [ ] 3.2 Full check before merge as listed in AGENTS.md.
