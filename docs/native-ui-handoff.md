# Native app: state and open work

The native client (`crates/splitty-gpui`) is the desktop app that CI builds
and releases publish for Windows, macOS (Apple silicon and Intel) and Linux; it
is the desktop client. The CLI uses the private control and native endpoints. Builds and packages are described in
[development](development.md#the-native-app); the acceptance records of the
individual features are in the [GPUI runbook](gpui-spike.md).

## Local Screen lifetime

One ordinary launch starts a private helper through the sibling CLI or the
selected WSL backend, or takes one over that waits after a crash. Local Screens
end with the app. Remembered SSH Screens restore independently. Workspace smoke
runs and explicit `--fresh-desktop` launches use a fresh helper and leave
existing desktops alone.

## The app that is open on a host

Other devices reach the Screens of an open app over SSH, see [Your open Screens
on another device](open-screens.md). On the reaching side the app is one more
source beside its host, with the address `<host>/<instance>`
(`workspace/open_desktops.rs`): a group of its own below that of the host, its
Screens in the host's panel and on the Hosts page, no new Screen and no ports of
its own. Names and ports go by the machine (`WindowWorkspace::machine`,
`Workspace::host_title`). On the side that is reached, `workspace/devices.rs`
marks the Screens with the devices that have them open, says who was there, and
asks before the app ends under somebody.

## Agent sessions

On Linux, macOS and Windows with WSL, recognized local agents get a [Terminal / Chat switch](agent-sessions.md).
Compatible Linux SSH screens use the bridge for the owning connection.
[Architecture](architecture.md#agent-session-view) explains how input and history are separated. Keep that
separation: a message goes only into the terminal of its pane, and nothing about the displayed history may
decide who receives it.

- `workspace/agent/prompt.rs` knows the input lines and dialogs of the CLIs. When a CLI changes its layout, add
  its screen to the tests there. `typing.rs` types, `live.rs` decides between composer and embedded terminal.
- `splitty-agent/src/host/identity.rs` decides which conversation a terminal shows, `host/claude.rs` reads
  Claude's records about its processes. Test new evidence there first.
- The CLIs used for verification: Claude Code 2.1.356, Codex 0.179.0, Antigravity 1.6.2 and OpenCode 2.0.29.
  After an update of a CLI, check: start, first message, a message while it works, Stop, an approval, `/model`,
  a new conversation, the session list, and for Claude Code `←`, `claude agents` and `claude attach` in two
  terminals at once.
- Not verified on a device: macOS and a real SSH host.

The signed Mac app needs the four SSH server archives inside the adjacent
`splitty` executable. It owns new desktop connections. The separately
distributed macOS SSH host binary serves a different role. Run the signed
helper test when packing the app, before creating its disk image.
The tab picker starts advertised CLIs in Chat. Keep the optional expert confirmation
single-use and separate from profile inheritance.
The drawer's Agents overview also finds ordinary CLI tabs without opening chat.
The agent composer stages images locally in `workspace/agent/media.rs` and
rechecks the destination after the existing source paste operation. Preserve
ordinary text paste, clipboard bitmaps on Windows, TIFF on macOS and the no-resend rule.

## Working on it

Read [AGENTS.md](../AGENTS.md), this file, [architecture](architecture.md), the existing
`architecture/client-core.c4` and `architecture/gpui.c4` components, and the
selected OpenSpec change before editing. Run `openspec list --json` from the
checkout and confirm its reported root. Build prerequisites and platform setup
are in [development](development.md#running-from-source) and the
[GPUI runbook](gpui-spike.md#build-and-run).

Workspace tests (`cargo test --workspace`) include the architecture check,
which needs LikeC4. Prepare its package and the terminal library before
compiling the app:

```sh
pnpm install --dir architecture
export GHOSTTY_VT_DIR="$(python3 scripts/bootstrap-libghostty-vt.py)"
```

Install the platform native dependencies listed in the runbook first. The
Ghostty bootstrap verifies pinned source/toolchain archives; do not reuse an
unverified library prefix. Private caches, build outputs, agent skills and local
test screenshots are not prerequisites shipped by Git. Use the repository's
commands rather than paths from an earlier session's temporary environment.
Keep temporary fixture paths short enough for Unix sockets.

## Implemented and verified (checkpoint 2026-11-08)

- Real local terminals, Screens, splits, tabs, pane movement and existing local
  floating/transfer/template tools; the native model projects the shared mux.
  The service names new Screens (`screen-names-v1`; the window sends no name)
  and the first Screen of an empty workspace goes out with `onlyIfEmpty`.
- Drawer navigation, wheel gestures, pin/autohide, Screen placement, transitions,
  live full titles and leading application symbols, notifications and settings.
- Exact-host Drawer navigation/Ports, explicit remote Screen creation with
  host-owned default names, bounded canonical observation and revocable follow.
  Detach preserves host work; reconnect never replays creation. The service
  stores a host's Screens when a connection to it becomes ready; while the host
  is connected, the window reports its live catalog whenever it differs from
  the stored Screens (new, renamed, terminated, closed with the last pane) with
  `hub.catalog.observe` (`native_workspace/host_catalog.rs`), so a reconnect
  does not list removed ones while the host is not ready. The report has no
  pane counts; the service keeps its stored ones (`hub-host-state-v1`; an
  older service is sent nothing). Remembered remote Screens are written per
  host (`remoteScreens.updateHost`); an older service is only read.
- Ports: each daemon owns a durable shared catalog (`port-catalog-v1`), including names and manually added services. Native clients merge it with session-scoped discovery and local forwarding state. Host naming/removal and local port/bind/restoration controls are separate. Local bindings default to loopback; explicit LAN/VPN or wildcard bindings and automatic free-port selection are supported. Established tunnels retain their address across rebuilds. `remote.autoForwardPorts` still belongs to the local service; catalog edits never trigger it. Legacy personal names can be copied explicitly with Save on host; connecting does not overwrite shared names.

- One captured local/remote rename editor: double-click/F2/context menu;
  Enter/Blur commit, Escape cancels. Names change only after canonical readback.
  Hover actions have a fixed lane, preserving title hitboxes and a full tooltip.
- OSC 52 clipboard writes of a program in a pane (`terminal_engine.rs`, the
  terminal's write callback): live output only, the standard clipboard, at
  most 64 KiB of UTF-8, and only while `terminal.allowOsc52Write` of the
  window's own settings is on, for local and host panes alike. Clipboard
  reads stay unanswered. There is no notice after a copy yet.
- Synchronized output (DEC private mode 2026, `terminal_engine.rs`): between
  a program's `CSI ? 2026 h` and `CSI ? 2026 l` the view paints the frame from
  before the update, so output that arrives in several chunks, as from a
  host, never shows half drawn. The hold ends with the mode's reset, a
  resize, a reset, a scroll or selection in the view, a search query, or one
  second after it began (`SYNCHRONIZED_UPDATE_TIMEOUT` in `terminal.rs`).

- Closing the last pane of a Screen removes the Screen on its server (mux
  reducer, local and host alike); the window drops it through the catalog and
  shows another Screen. For a service of an earlier version, which keeps the
  Screen without panes, `SourceRuntime` sends `close_screen` after the close
  of a pane the window requested settles (`screen_ran_empty`). Two centered
  pages share `workspace/empty_page.rs`: a window without any Screen offers
  "New Screen", and a Screen without panes that the window only observes (a
  process exited on such a service, or another client closed the pane) offers
  "New terminal", which also works on a host Screen. Their look is covered by
  view tests of structure only, not by a rendered image.
- Pane, tab, Screen and window closes and the template review ask the
  service what the close ends (`mux.assess_close`, `close-assessment-v1`)
  before they prompt: `Workspace::assess_then_decide` in `workspace.rs` sends
  `Command::AssessClose`, the source runtime answers with
  `Update::CloseAssessed` (`CloseImpact::Unknown` without the capability, on
  failure or after five seconds), and the prompt is worded from the answer,
  scratchpads and annotations included. The close plan keeps only the
  identity and pending-state checks. View tests answer the assessment with
  `answer_close_assessment`, a fake service built from the model's snapshots.
- The template dialog has no file name field: `template.create` sends the
  name and the service names the file (`template-names-v1`); an existing
  file comes back as `OverwriteRequired` with its name, and the confirmation
  saves the same name with `overwrite`. A local service without the
  capability refuses the save with an update notice.
- Scratchpad editors (`workspace/scratchpad.rs`) save with `ifVersion` from
  `ScratchpadVersion` when the source announces `scratchpad-versions-v1`
  and ignore snapshots below the version their own save is expected to
  become; the two-second hold after a save is left only for services
  without versions.
- Viewer annotations take their anchors and the review from the pane's
  service (`viewer-reviews-v1`): `workspace/viewer/notes.rs` sends
  `Command::AnchorViewer` when the version shown or the annotations' targets
  change and `Command::ReviewViewer` when it copies, sends or answers a
  review; `native_workspace/viewers.rs` answers with `Update::ViewerAnchors`
  and `Update::ViewerReview`. An annotation without an anchor for the
  version shown is listed at its recorded lines without a mark. A host
  without the capability gets a notes panel that asks for its update. The
  notes have no view tests yet.

Current checks: **268 client-core tests, 190 GPUI tests, 17 architecture tests**,
strict touched-crate all-target Clippy, formatting and affected strict OpenSpec
validation at that checkpoint; later feature work added to them. The Linux
platform patch additionally has eight targeted event tests (four added) and
strict platform Clippy. Full commands/evidence are in
[the GPUI acceptance record](gpui-spike.md#completed-rename-and-windows-preview-checkpoint-2026-11-08).

Actual Linux windows prove creation on B while A remains usable during delayed
confirmation, real Detach/Reopen with the same session, and B rename via
Enter/Escape/Blur without changing A's selection or any session/process/SSH
inventory. The fixture uses private `.invalid` hosts and an owned SSH-shape shim.
It is not real OpenSSH installation/update acceptance.

## Windows

The application has any number of windows in one process (`desktop-windows`
spec). They are views of one client: `main.rs` starts one worker with the
first window, and `splitty_gpui::windows` (`Windows`, an application global)
reads the worker's one update stream and hands each update to its window,
in order. `Workspace` is the view of one window; it stamps its commands with
its `WindowId` (`Commands`), reads its part of the stream through
`UpdateSource`, and is built by `Workspace::new_in_app` for every window of
the application. A view test builds a view with a queue of its own
(`new_with_worker`), as before.

Each window reads a model of its own Screens (a projection, see
[architecture](architecture.md#client-connections)), so the view code never
sees another window's Screens. What crosses windows goes through `Windows`:

- **Opening**: `Windows::open` issues the ID and opens the platform window
  (`open_window` in `main.rs`, with the decoration chosen at the application's
  start), which GPUI does in a later turn of the event loop. In the step in
  which it opens and registers, `OpenWindow` tells the worker what it starts
  with. The window that asked can have closed by then; the worker takes the
  new one all the same, and one it refuses goes with `WindowClosed`. A window
  that opens later gets the state every window shows (appearance, profiles,
  hosts, forwards) from what `Windows` kept of the stream (`prime`), after its
  first model.
- **Moving a Screen**: the Drawer row's menu and the commands
  `screen.move-to-new-window` and `screen.move-to-next-window` send
  `MoveScreenToWindow` or open a window with the Screen. The window that
  loses the Screen parks its terminal views (`Windows::park`, from
  `reconcile`), and the window that gets it takes them in `ensure_pane`, so
  the same `Terminal` entity is shown there. The worker sends the giving
  window its model first. A parked view nobody takes within five seconds is
  dropped: its Screen closed. A whole group (the local Screens or a host's)
  moves with one `MoveScreensToWindow`, or opens a window that starts with
  it, from the host's panel and the two `screen.move-group-…` commands.
- **Closing**: a window that is not the last sends `CloseWindow` and goes
  when the worker answers `WindowClosed`; its Screens are in another window's
  next model. A window whose last Screen left it closes the same way
  (`close_when_emptied`). The last window and `window.quit` run the assessed
  close of the application.
- **Once per application**: the SSH dialogs are one global `Prompts`, and a
  change of the key bindings in one window is the base of the next change in
  any (`AppliedKeyOverrides`). Each window still holds its own notification
  ledger: an event is added in the window that holds its Screen, and the
  unread marks of a Screen that moves stay behind.

`--workspace-smoke` ends by handing a Screen to a new window and taking it
back, and passes only if the same terminal view came along both ways and the
emptied window closed. Not seen with two windows: macOS and Windows
(decoration, traffic lights, the hidden start on Windows), dragging, and the
bounded command queue under input in two windows at once.

## Startup

Until its workspace arrives, a window shows a startup page
(`workspace/startup_page.rs`, the empty page's column with a spinner): the
phase the start is in, or why it failed and in which phase. On Windows
without WSL arguments `main` starts the WSL preparation
(`startup/wsl.rs::prepare`) on a thread of its own before the window opens,
so WSL boots while the window is created; the workspace worker forwards its
phases (looking for distributions, starting the distribution, installing the
backend) and then reports starting the backend and connecting. A warm start
runs two `wsl.exe` calls one after the other: the inspection and the
backend itself;
listing the distributions (no remembered one) and installing (first start of
a version) add one each. A failure stays on the page instead of ending the
app, with a button that starts the application again; closing the window
kills a running `wsl.exe` call of the preparation.
The hidden Windows window still waits up to one second for the backend's
appearance before it shows. Not yet seen in a real Windows window; the
provisional choices are NSP-2 and NSP-3 in `openspec/open-decisions.md`.

When the service ends under a running application, every window keeps what it
shows and says so with the sign of a host that is away
(`workspace/host_sign.rs`). The button there starts the application again
(`workspace/restart.rs`, `startup::start_again`): the same file and options,
on macOS through `open -n` for a bundle. The old
instance ends once the new one runs. Where only the connection to the helper
broke, the helper waits for that with all of its Screens
(`docs/open-screens.md`). The provisional choices are RSL-1 to RSL-3 and
DWC-1 to DWC-3.

The page is drawn in the appearance the last window applied. The settings
live with the local service, on Windows inside the WSL distribution, so the
app keeps the selection it applied (UI theme mode and names, interface font,
zoom, terminal palette names, terminal font and size) in `last-appearance.json`
in the configuration directory of the computer it runs on, on Windows
`%APPDATA%\splitty\` (`AppearanceMemory` in `splitty-client-core`'s
`appearance/remembered.rs`).
`Workspace::new` resolves it in the theme catalog while the window is built
(`remember_appearance`), and every applied snapshot of the local service
rewrites the file when its selection differs. The file is no setting: no
service reads it, and without a usable file the built-in look is shown as
before. A smoke run and a start with an explicit WSL target leave it alone.
Not yet seen on Windows; the provisional choices are NRA-1 to NRA-3 in
`openspec/open-decisions.md`.

## Actions that need a newer server

A feature whose operation needs a `mux.welcome` capability is gated in the
command layer of `splitty-client-core`, not hidden in a view: the window
offers the action whatever server a Screen belongs to, and
`native_workspace/capability_gate.rs` maps each such command kind to its
capability. `SourceRuntime::command` keeps the capabilities of the
connection's welcome and, for a command whose capability is missing, sends
nothing, settles the window's pending state with the command's own
rejection and publishes `Update::ServerOutdated`, which the window shows as
its status ("the local service" or "the host's daemon" is older than the app
and needs an update). Only capabilities decide, never a version. A new
feature that needs a newer server adds one row to `required_capability`.
Older checks that change what a command does (a close without
`close-assessment-v1` asks generically, a tab drop without
`tab-placement-v1` is not offered as a target) predate the table and stay
where they are, and so does the template extraction's own check of
`server-templates-v1` in `SourceRuntime::command`, which answers through the
template result rather than a status. A refusal that does come back from a
server (`mux.op_failed`) is an ordinary status message as well
(`Operation rejected: …`, for a transfer `Move rejected: …`). Rows today: the
group drag (`layout-arrange-v1`) and the group transfer
(`tab-group-transfer-v1`).

## Tab groups

The empty area of a tiled group's tab bar, right of its tabs and new-tab
actions, drags the whole group (`render_group_grip` in `workspace.rs`). A
double click there or on a tab maximizes the group (`workspace/maximize.rs`,
MMG-1 and MMG-2 in `openspec/open-decisions.md`). What the first click of a row
hit is kept (`header_click`), because it can bring something else under the
pointer; the clicks after it count for that place. The
bar of a maximized group is dyed and leads with the button that brings the layout
back (`maximize/look.rs`), the same in the drawing of a Screen that slides out. A
minimized group or tab leaves the layout (`workspace/minimize.rs` here and in
`splitty-client-core`, MMG-3 to MMG-5, MST-1 to MST-3) and waits on the shelf under
it. Both can be dropped there; while nothing waits, a drag has a shelf over the lower
edge of the layout. The shelf that holds something is
outside the sliding layer: between two Screens of which only one has a shelf, the
layout area changes its size and the slide is left out. `group_motion.rs` draws
the outline between the places of a group. The drop targets are a single tab's (`Dragged` in
`workspace.rs`); `workspace/group_move.rs` in client-core turns a drop into
one `arrange_panes` of the root layout the window shows, each group's shown
tab as its active one (TGD-1 to TGD-5 in `openspec/open-decisions.md`).
Floating groups move by their own header. Not yet tried in a running window.

The tab menu's "Move Group to Screen" (groups of more than one tab, tiled or
floating) sends the whole group to another Screen of its server with one
`move_tab_group_to_screen` (`tab-group-transfer-v1`). Client-core captures it
as a `GroupActionTarget` (`workspace/catalog/transfer.rs`) and runs it through
the single tab's transfer path: one pending transfer listing every moved
pane, the same verification and follow to the group's shown tab (TGT-1 to
TGT-5 in `openspec/open-decisions.md`). The menu entry and its submenu were
not tried in a running window either.

## Running HTML documents

An HTML file runs in its viewer pane in the system's web engine, on Windows (WebView2)
and macOS (WKWebView), as soon as it is in sight (`viewer.runHtml`).
[Architecture](architecture.md#viewer-panes) explains the design, `access-control` and
`viewer-panes` the guarantees.

- `Workspace::sync_running` (`workspace/viewer/running.rs`) decides before each frame
  what starts, what makes room and what is covered by the rendered view.
- The rendered view leaves when the engine has painted. On Windows
  `web_view/windows/document.rs` hears that from the engine's `firstPaint`; on macOS the
  end of the load counts, which can show an empty pane for a moment.

- `web_view.rs` owns the running document and the app's side of focus and keys.
  `web_view/policy.rs` says what a document may do, `windows.rs` and `macos.rs`
  hold the engine to it. `workspace/viewer/running.rs` ties it to a pane.
- After a change to any of these, and after an update of GPUI, run
  `cargo test -p splitty-gpui --test web_view` on Windows and macOS. It opens a window for some
  seconds and runs `tests/web_view/hostile.html` in the real engine: listeners on
  the host must hear nothing. When an engine gains an interface that reaches out,
  add an attempt there first. On Windows the test prints the features that an
  update of the engine has added and `PERMISSIONS_POLICY` does not name. The window tests (`running/tests.rs`) use an engine
  that only notes what it is told.
- Windows: an engine folder is shared by the app's processes and wants the same
  arguments from each. Change an `Engine`'s folder together with its arguments.
- macOS: WebRTC is turned off by a switch that WebKit does not document. A
  version without it runs no document and says so.
- Limits: nothing on Linux. A document cannot be annotated while it runs, so
  comments show the rendered view. That one marks a passage of HTML only where its
  place in the source is certain. A
  screen reader does not see into it on Windows, and a document always hears
  `none` at the end of a drag there. On macOS nothing can be dragged within a
  document, a file input opens no dialog, and the context menu has no Cut.
- Not verified by hand: macOS. CI runs the engine test there, which shows that a
  document stays isolated.

## Web pages in panes

A page pane shows a web page in the same engines, with rules of its own
(`web_view/windows/page.rs`, `web_view/macos/page.rs`).
[Architecture](architecture.md#viewer-panes) explains the design, `page-panes` and
`access-control` the guarantees.

- The same engine test covers it, with a small development server of its own
  (`tests/web_view/pages.rs`): live reload over a WebSocket, a login for each host
  apart, a server that comes late, another port of a host, and what is refused. The
  window tests are in `workspace/viewer/page/tests.rs`.
- Limits: nothing on Linux. On macOS a page's dialogs and its file input do not open,
  and the store of a host lasts only from macOS 14 on. A page's own requests to another
  port of `localhost` reach the window's computer, as in the system browser.

## Reviewing a branch

`branch-changes-v1`; [Files and editors](files-and-editors.md#review-changes) describes the use,
`viewer-panes` and `mux-protocol` the guarantees.

- `workspace/viewer/checkout.rs` knows what a pane compares, for reviews and explorers alike,
  and holds the button, the menu and the list behind it. The list is the panel of the command
  palette with other entries (`PaletteList`).
- What the window says about a comparison comes from the patch or the list in view, not from
  the record or the choice: those can already be about the next one.
- A tick is a digest of a file's patch without its line numbers. Whatever changes how a patch
  is written changes the ticks, so leave out of the digest what is no change of the file.
- The line of an explorer is drawn around its view (`render_viewer`), which knows nothing of it.
- Whatever asks the service about a checkout goes through `Workspace::ask_checkout`. The answer
  comes on the channel of the question, which closes where the service does not know it.
- The view tests in `running/tests/comparisons.rs` and `running/tests/changes.rs` answer for the
  service.

## Editing in a file pane

`viewer-write-v1`; [Files and editors](files-and-editors.md) describes the use, `viewer-panes`
and `access-control` the guarantees.

- `workspace/viewer/edit.rs` keeps the text of each edited pane (`Edits`), what it was made
  from and what has become of the file since. `sync_edits` compares them after each poll.
- `edit/colors.rs` gives the library's field the colors of the source view.
- A close asks through `unsaved_with`; `save_all` saves first, and `edits_since` stops what
  was agreed to before the newest text. A new way to close something has to ask it too.
- The window tests in `edit/tests.rs` answer for the service, with a file that others change.

## Files in the explorer

`viewer-files-v1` and `viewer-trees-v1`; [Files and editors](files-and-editors.md)
describes the use, `viewer-panes` and `access-control` the guarantees.

- `workspace/viewer/folder/` has one file per concern: what is chosen (`selection.rs`), the
  context menu (`menu.rs`), the commands of the palette and the steps of the assistant
  (`commands.rs`), names (`names.rs`), moves and their undo (`moves.rs`), drags
  within the window (`drag.rs`) and out of it (`out.rs`), transfers (`transfer.rs`).
- Whatever ends a drag has to take it or refuse it. A drop that no element takes falls
  through to the elements around it, so a folder that takes nothing stops it itself.
- A transfer lives in the line that shows it. Without the line, the pane or the
  connection it ends, also where another program is reading a file.
- `crate::drag_out` is the only way to the system's own drags. GPUI knows paths only, so
  promised files have a data object on Windows and a drag of their own on macOS.
  `tests/drag_out.rs` tries it with Explorer, on a desktop that nobody sees.
- The window tests in `running/tests/files.rs` answer for the service.
- Open: promised files on macOS have only been compiled, and a drag out of the window by
  hand has not been tried on any system. Linux takes only files of its own computer.

## Voice

Dictation and the assistant (`crates/splitty-voice`, `workspace/voice`,
`client-core::assistant`). [Architecture](architecture.md#voice) explains the design,
[Voice](voice.md) is the guide, and the changes `dictation` and `assistant` hold what
was measured and decided.

- Tests need neither a microphone nor the service. The feature `test-util` of
  `splitty-voice` replaces both (`testing.rs`, a quiet hum or a WAV file as the
  microphone), and `workspace/voice/tests.rs` plays whole requests against it.
- The instructions, the tools and the choice of the model are only as good as the
  sentences they were tried with. Try [these](assistant-sentences.md) against the real
  service before they change.
- What a terminal is like after a command (`workspace/voice/look.rs`) is read from its
  prompt and from the server, which tells up to a second later that a program runs.
  New kinds of prompts belong into its tests. Whether the command has failed is known
  for bash and zsh with the integration of Splitty, and guessed from words elsewhere.
- Open: real microphones on macOS and on Linux with Wayland.

## Architecture boundaries and recent regression lessons

- Server mux state, session lifecycle and host launch defaults remain canonical.
  `splitty-client-core` owns UI-free source collections, transport/runtime policy
  and bounded resource admission; `splitty-gpui` owns interaction/projection.
  Native connections use the shared framed transport and operation catalog.
- Keep logical host-group interest separate from current execution authority.
  Capture window owner, source/connection and Screen identity in callbacks;
  aliases, selection and raw IDs cannot retarget them. Default remote close is
  Detach; assessed Terminate is separate. Never replay input or mutations.
- New remote commands must pass **both** outer worker source admission and
  remote dispatch. `RenameScreen` was accidentally still local-only at ingress;
  `validate_worker_command_source` now supplies that same gate to the regression
  and production worker. A driver-only test had missed it.
- Rename target validity survives a transient mutation barrier so editor input
  stays intact; start/commit use stricter admission. Active-platform-window
  state is required for a meaningful GPUI Blur test. Background readback must
  not steal editor or terminal focus.
- Linux X11 previously drained native events indefinitely and starved foreground
  updates, filling both bounded queues and rejecting input. The explicit pinned
  [platform patch](../vendor/gpui_platform_linux/SPLITTY-PATCH.md) bounds raw batches
  and schedules one woken weak continuation, preserving repeat/XIM ordering.
  Keep its version/archive/file provenance and Apache license. Do not replace
  this with larger application queues, input replay or hidden registry edits.
- The Ghostty engine boundary remains separate from GPUI rendering. Terminal behavior belongs to the emulator adapter; input and painting belong to the view.

## Window chrome

Appearance separates interface styling, window decoration, title-bar colors and
window buttons. `appearance/titlebar.rs` resolves geometry and color sources;
`chrome.rs` renders the result and delegates close intent to the workspace. The
interface's System profile follows desktop light/dark and typography while
preserving the saved named theme and font choices. See
[themes](themes.md#native-appearance-and-window-decoration).

Terminal text has its own font: `NativeAppearance::resolve` chooses the
installed family of the `terminal.fontFamily` setting, else of the UI theme's
`terminal-font-family`, else none (the bundled font), and takes
`terminal.fontSize`. `Workspace::apply_terminal_font` hands both to every
`Terminal::set_font`, which restages like a zoom change: the next layout
measures the face and the PTY learns a grid that changed; zoom scales the
configured size. A face other than the bundled one carries the bundled font as
its fallback family, which GPUI's Linux text system honors per character. The
Windows and macOS text systems look fallback families up only among installed
fonts, not among fonts the app registered, so `shape_row` also draws a non-ASCII
cell in the bundled face where the chosen face has no glyph and the bundled
one has (`cell_face`; on Windows a missing glyph is the `.notdef` glyph, told
apart by its bounds). Chrome that shows text in the terminal face (viewer,
notes, drawer, program status) keeps the bundled font.

The GNOME decoration profile uses libadwaita header metrics: 34px hit targets,
3px control spacing, 24px circular faces, original 16px symbolic canvases and a
bold title. Inactive titles and controls dim together. The separate local icon
adapter resolves four symbolic SVGs from XDG icon directories and recursive
theme inheritance, then installed hicolor/Adwaita fallbacks. It bounds reads and
inheritance, validates SVGs with GPUI, and retains only their bytes. Portal theme
changes reload them on the background executor; rendering does no filesystem
lookup. Unavailable symbols use the existing Kit icons. No GTK dependency or
copied Adwaita artwork is needed; arbitrary GTK CSS remains outside this profile.

Header side padding accounts for Adwaita's negative horizontal margin and the
actual client border width, including tiled and maximized edges. The pinned
Linux text adapter preserves variable-font weights through selection, shaping,
metrics and rasterization; requesting Bold must not resolve to the Regular
instance of the same font. Renderer regression tests use original miniature
font fixtures, not bundled desktop fonts.

Geometry follows the [libadwaita 1.10 header stylesheet](https://github.com/GNOME/libadwaita/blob/1.10.0/src/stylesheet/widgets/_header-bar.scss).
The icon adapter implements the SVG window-control subset of the
[freedesktop icon-theme lookup rules](https://specifications.freedesktop.org/icon-theme/latest/).

Linux client frames use a per-window radius in the pinned component wrapper.
The pinned WGPU renderer clips every content primitive to the same silhouette;
window shadows keep their rounded geometry outside it. This is window-wide
clipping, independent of GPUI's rectangular element masks. Wayland and X11 pass
current scaled frame bounds and radii on every draw. Maximized and tiled corners
are square where they meet the screen edge. Keep vendor archive/file hashes and
licenses, and replace the patches only after equivalent upstream support passes
real-window and GPU readback checks.

macOS/Windows choose native versus custom decoration at startup and need a
restart after changing decoration or title-bar colors. Their native caption
behavior needs visual validation on those platforms.

## Themes

The app resolves UI themes and terminal palettes in its own catalog
(`crates/splitty-gpui/src/appearance/`): GPUI Kit theme sets and Ghostty theme
files, bundled from `crates/splitty-gpui/themes/` and read from the themes
directory. The service stores only the names; which palette name the
terminal settings choose is the server core's rule. [Themes](themes.md) describes the
formats and the `splitty` block; `scripts/vendor-themes.py` refreshes the
bundled third-party files. The Splitty themes in `themes/ui/splitty.json` and
`themes/terminal/splitty/` are edited there directly.

## Program status

Each source keeps the root records (OSC 7501) its current connection reports
once its `mux.welcome` listed `program-status-v1`
(`crates/splitty-client-core/src/workspace/program_status.rs`); a host that is
older or not connected shows nothing. The window
(`crates/splitty-gpui/src/workspace/program_status.rs`) draws a pane's state as
a monochrome glyph before the title, on the pane's tab and on its row in the
Drawer: pulsing between its colors at work and at rest for a working program, in
the warning color for a waiting one, a check or a cross for a done or failed
one; on the tab the state and the record's message are its tooltip. A program at
rest shows a muted glyph there unless the title starts with an icon of its own,
which then stays; a state to notice takes the place of the title's icon
(`title_mark`). An agent's glyph has the color of its tool: in full while the
agent works, halfway faded into the muted text at rest (`SignColors`, for tabs
and the Drawer alike), so that agents at work and states to notice stand out. An
agent without a record counts as working while a spinner turns in its title. A
plain terminal has a dot in the Drawer alone, in the color of the row's text
while a program runs and a ring at the prompt. A rail beside the Drawer's rows
joins the tabs of one group; the rows of all groups start at the same place. A
Screen shows no unread count: the dots of its rows say what is unread, and one
dot on the Screen in the color of the worst, or of a waiting program before all,
stands for them while the rows are folded away. The glyphs come from the
terminal face the app carries. A Drawer Screen and a host group caption show a
waiting pane, also for a host's Screens the window has not opened; the host's
panel and the Hosts list word such a Screen as "Waiting". A done or failed mark
goes once the pane is seen (a second in view on the shown Screen of the focused
window, or at once in the watched pane), the same rule as for unread
notifications, and returns only for a newer record; what was seen is kept in
memory per window.
Reports the server marked `notify` carry the server's notice and become
notifications under `notifications.programStatus` (a row in the notification
settings); the server suppresses the finished-command notices of a session that
holds a record, and bells are no notification. The
outgoing Screen of a transition and a dragged tab show the title's own icon
only, as they show no scratchpad marks.

## SSH questions

Passwords, key passphrases and host key confirmations OpenSSH asks the local
service come to the window over the protocol, the same for the embedded
service and the WSL backend (remote-hosts, SSH Questions Of The Local
Service). The service announces `ssh-prompts-v1` and sends
`ssh.prompts.changed`; the worker
(`crates/splitty-client-core/src/native_workspace/ssh_prompts.rs`) then reads
`ssh.prompts.get` on an API stream of its own, opened at the first
notification, publishes `Update::SshPrompts` and sends
`CommandKind::AnswerSshPrompt` as `ssh.prompts.answer`. A service without the
capability is polled once a second until it refuses a read. The window
(`crates/splitty-gpui/src/askpass.rs`) opens one dialog per question and
closes those whose question went; closing a dialog cancels its question. On
Linux and macOS the app executable is also the askpass helper the embedded
service starts (`embedded::askpass_helper`, first thing in `main`); the WSL
backend's helper is its own `splitty`. Started with `SPLITTY_SSH_ASKPASS=1`,
the askpass call of an earlier version that ran its own dialog, the
executable exits with status 1 and no window (`startup::stale_askpass_call`).
The Windows route has not been run on
Windows yet (SPP-1 in `openspec/open-decisions.md`).

## PTY size

The window follows the servers' size policy (terminal-sessions, Client
Activity Reports and Client Display of the PTY Size). The workspace marks a
key or pointer button, its activation and its resizing, and writes its
visibility and focus, into a cell it shares with the worker
(`crates/splitty-client-core/src/native_workspace/presence.rs`); the worker
greets each `pty-size-v1` welcome with `activity` or `idle` before it attaches,
sends `activity` to the connection of the shown Screen at most every 5 s,
`idle` to every connection once the window is hidden, and nothing of this to a
server without the capability. Each validated `size` reaches the terminal of
its session (`workspace/pty_size.rs`): the emulator runs at that size, the
pane's rest is hatched, a taller grid moves up as far as its cursor row needs,
and a badge with the size takes it over unless the policy is `smallest`. Not
yet seen with two clients on one session in a real window; the provisional
choices are NPS-1 to NPS-3 in `openspec/open-decisions.md`. The worker also
reports the other terminal tabs of a shown pane's tab group at that pane's
measured size and hides them with the group (terminal-sessions, Client Size
Reports; BTS-1 to BTS-3), so a tab switch neither resizes nor redraws.

## Versions

The settings have a read-only About section (`workspace/settings.rs`): the
app's version, the commit of the build where `SPLITTY_COMMIT` was set when it
was compiled (the release and packaging builds), and the version of the
window's local backend once its `build.get` reply arrived. A row whose value
is unknown is left out. The Hosts list and the host's panel show the version
of a connected host's daemon beside its state (`Connected · v0.3.2`). The
client keeps it from the `daemon.version` of the attempt's `remote.ready`
(`HostPresentation::daemon_version` in `splitty-client-core`), so it is known
for every connected host, not only where an update is offered; a host that is
connecting, offline or closing shows none, and so does one whose version was
missing or malformed. Versions of a host or backend are shown as bounded
plain text. The backend's commit and the daemon version of a host whose
connection failed as incompatible are not shown outside the update offer.

The workspace compares both with the installed app using the hub's SemVer
rules. The notices in `workspace/backend_updates.rs` work offline and stay
visible with the drawer hidden. A local notice offers a separate desktop
unless the WSL path was supplied explicitly. A host notice opens the current
entry in Hosts. The hub's actual offer determines the available replacement,
which may be older than the app. A version difference alone grants no action.

## Packages, CI and release

- Linux: `packaging/linux/native/build.sh` packs a deb, an rpm and a tar.gz
  (x86_64) with the executable, the `splitty` command and `shell-integration/`
  in `/opt/splitty`. macOS: `packaging/macos/native/build.sh` builds the ad-hoc
  signed `Splitty.app` (`com.splitty.native`) and its disk image for the
  host's architecture. Windows: `packaging/windows/native/bundle.ps1` packs the
  executable and the WSL backend archive into a per-user NSIS installer that
  replaces the web app of earlier releases in place; the app starts without
  arguments and installs its backend into the chosen distribution.
- Linux main and SSH prompt windows use `app_id` / `WM_CLASS` `splitty`, matching
  `splitty.desktop` and its `StartupWMClass`, so the desktop can associate running
  windows with the launcher icon and taskbar entry.
- CI lints and tests the app with the workspace on Linux, builds it on macOS
  and Windows, packs the Linux packages on Ubuntu 22.04 (installing the deb)
  and packs the macOS disk image. The release workflow publishes the native
  packages. The table is in [development](development.md#releases).
- The Windows preview folders with a launcher that named a distribution, a
  backend path and a configuration directory are superseded by the installer.
  The explicit `--wsl-*` arguments remain for isolated previews and tests
  ([runbook](gpui-spike.md#native-windows-preview)).

## Open work

- macOS runs and the chrome follows the web client's look; the gaps and
  deliberate differences are listed in
  [the GPUI runbook](gpui-spike.md#macos-preview-and-web-look-alignment-2026-11-09).
- `native-remote-screen-create`: **13/14 tasks**; only deferred full workspace
  checks remain. `native-remote-screen-rename`: **9/10 tasks**; same gate remains.
  Do not archive either as fully checked yet.
- The broader `native-remote-screens` change retains separate unfinished
  obligations. Its checklist is not superseded wholesale by these two changes.
  Inspect source and each task before accepting additional parity claims.
- Packaging: the macOS disk image and the Windows installer are built only on
  their CI runners; watch the first CI and release runs. CI compiles the app's tests on
  Windows and macOS but runs them on Linux only, except for the web engine test
  and some of the agent view on macOS. There is no native AppImage,
  no native package for aarch64 Linux, and the macOS app's
  minimum system version is whatever the build's linker targets; it is tested
  on the release runner's macOS only. The provisional packaging decisions are
  NDD-1 to NDD-6 in `openspec/open-decisions.md`.
- Windows: the app needs a WSL distribution; Windows without WSL has no
  desktop app (draft `native-windows-without-wsl`). Each start is an
  independent instance with its own backend that shares only the settings
  files with the others (draft `native-windows-one-backend`). The dialog on a
  first start with several distributions and the WSL settings section have
  not been seen in a real window.
- Vendored platform tests are workspace-excluded and require their explicit
  documented regression command.
- Real SSH daemon installation/update, individual Windows remote UX, broader
  terminal/IME/image parity and remaining remote-only/local-only capabilities
  still need their own acceptance. Local profiles/templates/transfers are not
  implicitly remote features. Native host-group reorder UI and remembered
  reference persistence remain unfinished.

- Windows: dragging a Screen out of a window or onto another, remembering
  the windows across restarts, and a second start that opens a window in the
  running application (`native-windows-one-backend`) are not built.
  Notifications do not follow a Screen to another window, and "Move to
  Screen" offers the window's own Screens only.

Start the next feature only with a fresh scope decision; avoid treating old
planning ideas or every unchecked task as an instruction to implement all of
them automatically.
