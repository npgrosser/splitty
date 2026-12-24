# Tasks

## 1. Vendored packages

- [x] 1.1 Move `gpui-component`, `gpui_platform_linux` and `gpui_renderer_wgpu` to the new versions with a three-way merge of the patches, and update their patch notes and upstream checksums; verify the checksums against the registry.
- [x] 1.2 Keep the window's rounded frame right with the renderer's new pass for opaque rectangles and its new shadow layout (`tests/client_frame.rs` with GPU readback, unit; planted faults are caught).
- [x] 1.3 Run the vendored packages' own tests for the patches: X11 event batches, copied files, variable fonts (unit).

## 2. App

- [x] 2.1 Adapt `crates/splitty-gpui` to the changed interfaces and set `rust-version`; verify with `cargo clippy` for Linux, and with a check for Windows and macOS targets as far as the host allows.
- [x] 2.2 Keep the order that opening a window at once gave: the worker hears of a window in the step in which it opens (`workspace/windows_tests.rs`, in-process), takes it also when the window that asked closed first, and has one it refuses closed again (`native_workspace/windows_tests.rs`, in-process); a question that goes before its window is open leaves no dialog (`askpass.rs`, in-process).
- [x] 2.3 Pass the view tests (`cargo test -p splitty-gpui --features ui-test-support`, in-process).
- [x] 2.4 Update the documents that name the packages, their versions or the Rust version.
- [x] 2.5 Check the real window on Linux: terminal input, split, menus, dialogs, themes with rounded corners, translucency and bevel, the system style, maximize and restore; compare its pictures with the version before.
- [x] 2.6 Check the real window on Windows: the workspace smoke with its 22 stages, caption buttons, dragging, menus, a second window, terminal input, translucency; compare its pictures with the version before.
- [x] 2.7 Build the Nix source package with the Rust version the app needs: `flake.nix` picks Rust 1.100 from a newer nixpkgs. Verified by evaluating the flake, building all three packages and entering the development shell in a container.

## 3. Completion

- [x] 3.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
- [x] 3.2 Full check before merge as listed in AGENTS.md under Checks, including the GPUI UI tests, `cargo deny check` and `openspec validate --specs`.

## Review record

Scope: the integrated change, with all vendored patches against the published sources, in a disposable copy. Reviewer: a model of a different family than the builder, without part in the work. No real windows; those are 2.5 and 2.6.

- **Review.** Probe: a window asks for a new one and loses its last Screen before that one is open. Expected: the new window gets a model or goes. Observed: it stayed on its start page for good, because the worker heard of the closed window first and refused the command. Also found with GPU readback and with tests: a clip that starts inside a pixel left one pixel in a rounded corner opaque, a panel nearly as large as the window lost its shadow, the system style kept the placeholder of the system font, and the renderer's lock file differed from the app's. All fixed.
- **Rejected.** A question of the local service that goes while its window is on its way opens a dialog that closes at once. The version before did the same: no dialog is left, and nothing answers the question.
- **Backlog.** Two older problems: the answer to an SSH question is lost when the command queue is full, and X11 can drop a key release.
- **Recheck.** The reviewer replayed the sequence in both orders against a worker with real terminals, with refused windows, a full queue and two openings at once, and found no window left behind and no panic. Two small points came out of the corrections and are fixed: the font was still read too early (checked in the running app), and the shadow rule was wrong in a window as small as its rounding (`tests/client_frame.rs`).
