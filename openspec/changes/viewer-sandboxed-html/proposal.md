# Proposal

## Why

Viewer panes render HTML inert: its markup and nothing else. Many HTML files that agents and tools produce only work with their scripts, such as charts and reports with inline JavaScript, exported notebooks, mock-ups of a user interface and single-file prototypes. They need the system browser today, outside the terminal and the review flow, and there such a file can reach the network with whatever its author put into it.

## What Changes

- **Run scripts in a viewer pane**: the header of a pane that shows HTML offers to run its scripts, on Windows and macOS. The document then shows in the system's own web engine, in the pane, with the window's menus and dialogs in front of it. The inert rendering stays the default. Running is a choice for this document in this pane, kept in memory only.
- **Nothing leaves the document**: no network, name lookups included, no file, window, program, download or device, and nothing of the window, its terminals or the service. The document is answered from memory at an address of its own, its response says what it may do, and the engine refuses the rest once more.
- **It follows its file**: a new version replaces the running one and keeps the reading position. A document that ends or hangs takes nothing of the window with it.
- **A file that comes back shows by itself**, in any viewer pane. So far a pane stopped reading after a failed read, and builds remove their output before they write it again.
- **The keyboard stays the user's**: a document gets it when its pane has the focus and never takes it. The window's shortcuts work while a document has it. The keys that move between panes reach panes that show a document.
- **A large HTML document can run** although it is too large for the inert rendering and shows its source instead.

Out of scope:
- Linux. GPUI embeds no engine's view there, and WebKitGTK cannot draw into another toolkit's window on Wayland. The header offers nothing there.
- Pages served by a development server or any other address: `viewer-webview`. It can reuse the embedding, with other rules.
- Loading files beside the document, and requests at run time.
- Comments on passages of the running document. They work on the rendered view and the source as before.
- Links. They do nothing in a running document, as in the inert one.
- Running scripts by default, or a list of trusted folders or hosts.

## Capabilities

### Modified Capabilities
- `access-control`: "Rendered Documents Are Inert" holds until the user has a document run; "Running Documents Are Isolated" is new.
- `viewer-panes`: "Showing A Document" offers to run HTML; "Keeping A Shown Document Current" reads on after a failed read; "Running A Document" is new.

## Impact

- Desktop app: a module for the running document with one engine each for Windows (WebView2) and macOS (WKWebView), and the viewer that owns its state.
- Two more vendored GPUI packages: GPUI implements views of the system inside its window on macOS only. The Windows platform and renderer packages gain the same.
- Windows needs the WebView2 Runtime, which Windows 11 and current Windows 10 have. Without it the pane says so.
- No change to the protocol, the service, stored data or the CLI.
- The draft expected a frame inside a web frontend, which no longer exists. Its design notes are carried over below.

## Carried-over design notes

- 2026-11-15, `remove-browser-access`: no browser window, Splitty origin, session cookie or frontend security headers remain, so none of their protections may be credited to this design. Native inert viewers remain the default.
- 2026-11-06, `viewer-renderers` (draft): renderers that run a document's code were left out there because they need this isolation.
- Security findings (`docs/security/findings.md`): SR-01 and SR-02 removed web content that shared the window's origin, SR-27 guarded navigation. This design has no shared origin and refuses every navigation.
- Remaining risk from the draft: a document can show anything inside its pane, including a fake prompt. What the user types there stays in the document.
