# Tasks

## 1. Views of the system inside a window on Windows

- [x] 1.1 Vendor `gpui_platform_windows` and `gpui_renderer_d3d11` 0.3.0 as published, with their provenance, and route the build through them.
- [x] 1.2 Composite native views beneath the window's content: transparent places in the scene, a second visual tree, clipping and a background of their own.
- [x] 1.3 Mouse, cursor, keyboard focus, reserved shortcuts and modifier keys between GPUI and a view. Unit tests in the package for what a scene shows of a view and for a drag that leaves it.
- [x] 1.4 Patch notes for both packages.

## 2. The running document

- [x] 2.1 One policy for all engines. Unit tests: it names no address, the sandbox opens no way out, only the document's own addresses and content are recognized.
- [x] 2.2 WebView2 in visual hosting, held to the policy by the engine once more.
- [x] 2.3 WKWebView with a scheme of its own, held to the policy by the engine once more. A version of the engine without the switch for WebRTC runs no document.
- [x] 2.4 The app's keys while a document has the keyboard. Unit test: every default key of every command can be reserved. Window test: a changed keymap reserves the new keys and gives the old ones back.

## 3. The viewer pane

- [x] 3.1 Run and stop in the pane's bar, also for HTML that is too large to be rendered. Window tests: a document starts inert, runs when asked, follows its file, and another document in the pane starts inert.
- [x] 3.2 Keyboard and focus. Window tests: pane navigation into and out of a document, a document that shows late or comes back, the pane's keys after the document left it, and the keys that the window uses itself (Arrange mode, Escape over the Drawer).
- [x] 3.3 A document that ends or whose file is gone. Window tests: the pane says so, runs it again when asked, and by itself once the file is back.
- [x] 3.4 Theme and zoom. Window test: a running document follows the scheme.

## 4. The isolation

- [x] 4.1 In-process test with the real engine and listeners on the host (`tests/web_view.rs`): a hostile document tries every way out that the specs name and more, nothing arrives, and what a document may use works. A stand-in cannot show it, since only the engine decides. It also covers the size that a document finds while it loads, and the reading position, the address and the scheme of a new version.
- [x] 4.2 Prove that the test hears a leak: without the headers and the script, and with the headers alone.
- [x] 4.3 By hand in the Windows app with real clicks and keys: pickers, clipboard, printing, full screen, new windows, dragging within and out of a document, a page that takes the focus, one that never returns, and ended engine processes.
- [x] 4.4 Run 4.1 in CI on Windows and macOS.

## 5. Integration

- [x] 5.1 Architecture map, `docs/architecture.md`, `SECURITY.md`, handoff, build and user docs, the agent guide, roadmap and open decisions.
- [x] 5.2 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 5.3 Full check before merge as listed in `AGENTS.md` under Checks, with the UI tests, the engine test and the acceptance script on Windows and the type check for macOS.

## Review record

Scope: the integrated change with both vendored packages against the published sources, in a disposable copy. Reviewer: a model of a different family than the builder, without part in the work. It has no real windows; what needs them is 4.3 and the acceptance record in `docs/gpui-spike.md`.

- **Review.** Probes: pages in the real engine on Windows, window tests, and the placement of views with a recording stand-in for the device. Verdict: hold. All ten findings were confirmed at the code.
  - Blocker, fixed: raising one of two overlapping floating documents changed the order without a commit, so the picture and the clicks disagreed. Repeated in the app with real clicks, before and after the correction.
  - Fixed: a rebuilt file came back without its keyboard; Arrange mode did not get its keys; a chart measured the wrong size while it loaded; a document that had moved itself to another address lost its reading position; its source became a dead end once the file outgrew the limit; the failed first read of another file left the old document running; one failing placement stranded the other views; hidden windows asked for files when their record changed.
  - Backlog: links in rendered documents, which open nothing although `access-control` promises it.
- **Recheck.** Probes: the first ones again, turned into expectations, and new ones for the keyboard during Arrange mode and a rebuild, for a third version of a document, for the way back after a reload, and for failing device calls. Verdict: the hold is lifted, all nine corrections settled. Two device errors remained, a commit that fails and an order that is put together halfway. Both fixed, the next frame repeats them.
- **Added after the recheck.** The builder's own check for completeness found two gaps: an engine hands a drag to the whole system, with files that the document has made, and several newer features of the engine were allowed. Dragging is now carried by the window (decision 11), and the features are closed.
- **Review of the additions.** Probe: the drag methods and the window's mouse routing, taken from the source, with stand-ins for the engine. Verdict: hold. A card let go of over a pane that floats in front of the document dropped into the document behind it. Confirmed at the code, fixed, and checked in the app as the reviewer asked. Fixed with it: an old drag could use up the next click or outlive a new version of the file, and two device errors in the order of the views were not repeated.
- **Focused recheck.** Probe: the same with GPUI's real hit test. 26 of 26 checks pass, 8 of 26 did before. Verdict: the hold is lifted. The correction itself had left one small gap, a view that is not told of a release elsewhere. It is fixed, and a probe for it fails without the fix. Two cases stay, because browsers do the same: the left button drops when it is released while the right one is held, and a drag that a slow document prepares can begin during the next press.
