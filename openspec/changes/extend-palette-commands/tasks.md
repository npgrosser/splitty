# Tasks

## 1. Commands

- [x] 1.1 Size the window, review changes and save the shown Screen as a template (unit: `keymap/tests.rs`; view tests: `workspace/command_tests.rs`, `workspace/terminal_menu/tests.rs`)
- [x] 1.2 Sizes of groups (unit: `workspace/sizes.rs`; in-process with the service: `workspace.rs`; view test: `workspace/arrange.rs`)
- [x] 1.3 A frame from the renderers on Linux and Windows, and the commands for screenshots (unit: `workspace/screenshot.rs`; view test: `workspace/command_tests.rs`; tried on X11 and Windows)

## 2. Documents

- [x] 2.1 Guide, keyboard reference, development, architecture and the notes on the patched crates

## 3. Completion

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - The reviewer is a GPT model and did not build the change, whose builder is a Claude model. It reviewed `main...` at `654d3eb4` in a checkout of its own, with the GPUI harness, simulated frames and a simulated clipboard.
  - It chose its probes itself. One gave a pane's screenshot a frame that arrives after the window has become wider. Expected: the pane alone, 800 pixels wide. Observed: 1,299 pixels, with a part of the pane beside it. Another widened a group a third time after the first of two answers. Expected: 80 percent. Observed: 70.
  - Lead decisions: all four blockers were confirmed and fixed now. A pane is cut out by its place in the very frame that is pictured, a step is exactly a tenth, a clipboard that does not take a picture is reported, and sizes that are on their way count. Alongside: unknown formats of a frame, the wait for the graphics card, commands for windows on a device with one window.
  - The first recheck closed three of them. The window still lost a step when the worker was slower than the time it remembered one for. The cause was the window guessing what the worker has, so the step is now worked out by the worker (EPC-4). It also found that the older of two copies could end up in the clipboard, which the order of the copies prevents now.
  - The second recheck closed the sizes and found the older copy of a picture still replacing a text that is copied before the picture is there. Not a blocker: that is a moment, the window tells of the picture, and copying again helps. It is in the backlog.
- [ ] 3.2 Final checks (AGENTS.md, Checks)
