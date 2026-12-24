# Design

## Context

The desktop app draws its window with GPUI and contains no browser engine. Its viewer renders HTML with a renderer of its own that knows no scripts. GPUI 0.3 can show a view of the system inside its window: it leaves a transparent place in its picture, and the system composites the view beneath. It implements this on macOS. On Windows it reports that it cannot.

A document can come from anywhere: a tool, an agent, a download, a host the user connected to. It may hold what an attacker placed there and, next to it, content of the user's project. The isolation therefore has to keep the document from the window and from the network alike.

## Goals / Non-Goals

Goals: scripts of a self-contained HTML file run in its pane on Windows and macOS; nothing leaves the document; the window keeps its menus, keys and focus; no engine is shipped with the app.

Non-goals: Linux, pages with an address, files beside the document, comments on the running view, links that open.

## Decisions

1. **The system's engine, not one that ships with the app.** WebView2 and WKWebView are present, updated by the system and cost no download. An own Chromium (CEF, drawn offscreen, as N5 foresaw) would behave the same everywhere, but adds more than 200 MB per platform and makes every Chromium security release a release of the app. The system browser needs nothing, but has the network and lies outside the review flow.

2. **Composited beneath the window, not as a child window.** A child window covers the app's menus and dialogs, cannot be clipped by a pane, and gets the mouse directly. On Windows the window's own content is therefore the upper DirectComposition tree and a view hangs in the lower one, WebView2 through its composition controller. GPUI's window receives all mouse input and hands on what the scene's hit test gives to the view, which is how macOS works as well. This lives in the vendored Windows platform and renderer packages, behind the interface that GPUI already has, so the app has one way to embed a view. It is written to be given upstream.

3. **Two layers that each hold by themselves where the engine allows it.** What the document may do is one policy for all engines (`web_view/policy.rs`), sent as the headers of its response: a Content Security Policy with only inline, `data:` and `blob:` sources and a sandbox without windows, dialogs and downloads, and a Permissions Policy without devices and system features. The engine then refuses the same again:

   | | Windows | macOS |
   | --- | --- | --- |
   | Requests | an event handler answers each one, the document or 403 | a scheme of its own, whose handler knows one address; content rules and the engine's list of allowed hosts block the rest |
   | Navigation, windows, downloads, programs, permissions | event handlers refuse | navigation and UI delegate refuse or offer nothing |
   | Screen capture | an event handler refuses | media devices are switched off where the engine has the switch |
   | Dragging | the window carries what is dragged, and offers it to the document only | the view allows nothing to be done with it |
   | Ahead of time, name lookups | a proxy and a name service that lead nowhere | content rules, and the switch of older versions |
   | WebRTC | removed from the document; the engine allows it through the dead proxy only | switched off in the engine; removed from the document |
   | Bridge to the app | host objects and messages off | no message handler |
   | Stored data | private mode | store in memory |

   Measured on Windows with listeners on the host: without the headers and the script, the engine's layer let nothing through. With the headers alone, connections made ahead and speculative loads arrived. So the second layer is not decoration.

4. **An address of its own for each document, answered from memory.** `https://<random>.invalid/` on Windows, `splitty-document://<random>/` on macOS. Both count as secure contexts, so the document has the same interfaces as in a browser. An opaque origin would take `localStorage` away and add nothing, since no other document shares the origin. Without its own response a document would have no headers. A document can move itself to another address below its own (`history.pushState`). Loaded again there it gets the document as well, so it keeps its place and its reading position. A link to such an address leads to something that does not exist, and is refused.

5. **Some interfaces are removed by a script that runs first in every frame:** WebRTC, the pickers that let a document write files or read folders, and the color picker that covers the screen. No policy covers them. A plain file input stays: the user picks one file, and the document cannot pass it on.

6. **macOS uses switches that WebKit does not document.** Nothing public turns WebRTC off, and the script of decision 5 may not reach an empty frame there. If a version of macOS lacks that switch, the document does not run. The other switches double what the headers and content rules say and are used where present.

7. **No channel.** The app hands the document nothing and does not listen. Comments therefore stay with the rendered view and the source. A channel for quotes could be added later without loosening the rest.

8. **GPUI's focus decides who has the keyboard.** A view that takes the focus unasked loses it again. The running document of the focused pane has the keyboard, also when it comes back after its file was built again, or after a click beside it. While the window uses the keys itself, as in Arrange mode, a menu or a drag, the window has it. One rule settles this before each frame (`settle_document_keyboard`), so that nothing that opens or closes has to think of documents. While a document has the keyboard, the keys of the app's commands are offered to the app first, and so is Escape while the Drawer lies over the panes. The commands that a terminal carries out, such as copying and scrolling, are the document's. A document gets the keyboard once it is shown; until then its pane has it, so shortcuts work while it loads.

9. **The viewer owns the state.** A running document belongs to the viewer pane's entry and ends with it. It waits behind the pane's source, and behind the notice about a file that cannot be read, because builds remove their output before they write it again. When it ends by itself, the pane says so and can run it again. A document that does not respond is not ended by the app: it may be busy, and the header can end it. Each document runs in processes of the engine, so ending it does not wait for its scripts.

10. **A document loads in its place.** Many measure the window while they load, for example to fit a chart into it. The engine therefore starts without the document, and loads it when the window shows the view at its size for the first time. The pane's background covers it until it has loaded.

11. **What the user drags stays in the document.** An engine hands a drag to the whole system, with files that the document has made, so letting go over the desktop would write one. On Windows the window therefore carries the drag itself (`web_view/windows/drag.rs`) and offers it to the document only, and only where the user can reach the document: not beneath a pane that floats in front of it. Boards and lists that are sorted by dragging work that way; without it nothing could be dropped in a document at all. The drag ends without a drop when another window takes the mouse, and when the document is hidden or loaded again. The engine takes no word on how a drag ended, so the document always hears `none`. On macOS a drag finds no taker, not even the document, until this can be tried on a device.

## Risks / Trade-offs

- **Not run on a Mac yet.** The macOS engine is type checked, and written against WebKit's sources. `tests/web_view.rs` runs the hostile document in the real engine, and CI runs it on macOS and Windows, so the first CI run decides. If it fails, `AVAILABLE` in `web_view/macos.rs` takes the offer away without touching anything else.
- A gap in the engine is a gap in the isolation. The engine is updated by the system, and its processes are sandboxed apart from the app.
- A document can show anything in its pane, also a fake prompt. What is typed there stays in it.
- Two more vendored packages have to follow GPUI's updates. Their patch notes list the changes.
- Without DirectComposition, which GPUI can be told to do without, Windows cannot embed a view. A WebView2 Runtime before version 144 (January 2026) cannot be told to leave a drag to the window. In both cases no document runs, and the pane says why.
- The first document of a start waits for the engine: 0.4 s in the measured case on Windows, against 0.1 s for each further one. Each document costs the memory of its processes until it is ended.

## Migration

None. Nothing is stored except the engine's own folder in the app's local data on Windows and compiled content rules on macOS. An older app ignores both.

## Architecture impact

One new component of the desktop app, `gpui_web_view`, used by `gpui_workspace` and using `gpui_keys` and the command registry of the client core. `docs/architecture.md`: "Viewer Panes" describes the running document, and the passage on vendored GPUI packages gains the Windows ones.

## Provisional decisions

- VSH-1 (2026-12-24): running is kept in memory per pane and document. The draft wanted it remembered with the pane.
- VSH-2 (2026-12-24): a document may write to the clipboard at a click. Alternative: remove both ways to copy, which breaks the copy buttons that many documents have.
- VSH-3 (2026-12-24): links do nothing. A script can turn any click into a link, so opening addresses would carry data out. Alternative: open one after the user confirmed the full address.
- VSH-4 (2026-12-24): Linux offers nothing. Alternatives: CEF as a download, or handing the file to the system browser.
- VSH-5 (2026-12-24): the system's engine on Windows and macOS, composited beneath the window's content, instead of an engine drawn offscreen (N5 of `native-ui-gpui`).
