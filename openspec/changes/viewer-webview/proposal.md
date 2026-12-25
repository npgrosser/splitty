# Proposal

## Why

Agents in Splitty build web applications and start their development servers in a pane. To look at the result, the user switches to the system browser, finds the port and keeps two windows side by side; on a host the port has to be forwarded first. A pane that shows the running application, reloads with its development server and follows the agent's restarts closes that gap.

The desktop app already shows HTML documents in the system's web engine on Windows and macOS. Those documents reach no address at all. A page needs the network, its own origin and a store that keeps a login, so it gets rules of its own and shares nothing with them.

## What Changes

- **Page panes**: a viewer pane can show a web page instead of a document. The page is loaded by the system's web engine from its own address, so its development server reloads it as in a browser.
- **Opening one**: "Open in Pane" for a link in a terminal or a chat and for a port in the lists; `splitty open http://localhost:<port>[/path]` from a pane; and the pane's address field.
- **`localhost` is the pane's machine**: in a pane of a host it means a port of that host. The window shows it through a forward, opens the forward when there is none, and follows it when it is built anew.
- **Waiting for the server**: a page whose server does not answer yet, or no longer, says so and appears by itself once it does.
- **Controls**: back, forward, reload, the address, "Open in browser" and the engine's developer tools.
- **Consent**: what a program on a host opens is loaded after a click, which holds for the port as long as its forward lives. What the user opens is loaded at once, and so is a page of this computer, where the program could open the browser itself.
- **Isolation**: a page gets nothing of Splitty and of the documents, has no access to devices or files, opens no windows in the app, and each host has a store of cookies and logins of its own.
- On Linux, where the app has no engine, the pane names the address and offers "Open in browser".

Out of scope:

- A browser: bookmarks, history, downloads, password storage, extensions.
- Requests of a page to other ports of its host. They work as in the system browser, where such a port is forwarded under its own number.
- A web engine for Linux.
- Annotations on pages.

## Capabilities

### New Capabilities

- `page-panes`: the pane, its record and what an older window shows instead, its addresses, how it is opened, its first load, waiting for a server, the controls, the behavior without an engine.

### Modified Capabilities

- `access-control`: what a page can reach and what it never gets.
- `cli`: `splitty open <url>`.
- `remote-screens`: each forward has a name of its own, by which a window tells it from the next one of the same port.

## Impact

- `crates/splitty-core`: the page's address in the viewer record, its check, the capability `viewer-pages-v1`, the `id` of a forward.
- `crates/splitty-server`: `splitty open <url>`, the `id` of a forward.
- `crates/splitty-client-core`: a forward for a page.
- `crates/splitty-gpui`: `web_view` with a second set of rules, `workspace/viewer/page.rs` for the pane, "Open in Pane" in menus and lists.
- `packaging/macos`: pages over `http` in the app's web views.
- An older window shows such a pane as a text with the address. An older service refuses nothing and stores nothing that it cannot read: it keeps the pane as that text.
