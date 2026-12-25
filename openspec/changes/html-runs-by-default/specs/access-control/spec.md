# access-control Specification Delta

## MODIFIED Requirements

### Requirement: Running Documents Are Isolated
A client MAY run the scripts of an HTML file without being asked, as the setting `viewer.runHtml` says (see `viewer-panes`, Running A Document). Any program that can write an HTML file and have it shown, on the client's computer or on a connected host, can therefore run scripts in the engine, so the isolation SHALL NOT rely on a decision of the user. The scripts of any other document SHALL NOT run. A running document SHALL reach nothing but itself:

- It SHALL reach no address, on the network, on the client's machine or of Splitty's service, by any means: a load, a request, a socket, a peer connection, a form, a navigation, a connection or name lookup made ahead of time. What it is made of SHALL come from the document itself, inline or as `data:` and `blob:` URLs.
- The client SHALL hand it nothing besides the document, the preferred color scheme and the zoom, and SHALL act on nothing that it says.
- It SHALL open no window, program, download, print or script dialog, and SHALL show nothing outside its pane except the menus, lists and tips of its own controls.
- It SHALL read no file except what the user picks for it in the system's dialog, and write none. Nothing outside of it SHALL take what the user drags in it.
- It SHALL get no device, location, notification or screen content, and nothing of the clipboard except what the user pastes into it. It MAY put text on the clipboard at the user's click or key press in it.
- It SHALL NOT take the keyboard from where the user has put it. While it has the keyboard, the client's own shortcuts SHALL keep working, and it SHALL get no key that the client uses itself at the time, for example in Arrange mode.

Each running document SHALL have an origin of its own, SHALL run in processes apart from the client's, and SHALL leave nothing behind that another document can read. The user SHALL be able to end it at any time, also when it does not respond. A client SHALL NOT run a document in an engine that it cannot hold to this.

#### Scenario: A document that reaches out
- **WHEN** a running document loads images, styles and scripts from an address that listens, requests it, opens a WebSocket and a WebRTC connection to it, asks to connect or prefetch ahead, submits a form to it, and navigates to it, itself and from a frame or a worker
- **THEN** nothing arrives at that address and the document stays in its pane

#### Scenario: A document that holds everything itself
- **WHEN** a running document has inline scripts and styles, a `data:` image, a worker from a `blob:` URL and uses `localStorage`
- **THEN** all of them work

#### Scenario: A document that wants the keyboard
- **WHEN** the user types into a terminal while a running document focuses itself again and again, also while it starts by itself
- **THEN** every key reaches the terminal

#### Scenario: Arranging panes around a document
- **WHEN** the user starts Arrange mode while a running document has the keyboard
- **THEN** the arrow keys and Escape act on the panes, the document gets none of them, and afterwards it has the keyboard again

#### Scenario: A document that never returns
- **WHEN** a script of a running document loops forever
- **THEN** terminals, menus and the pane's header keep working, and the user can end the document from there

#### Scenario: A file from a drag
- **WHEN** the user drags an element of a running document, which gives the drag a file of its own making, and lets go of it over the desktop or over a terminal, be it beside the document or floating in front of it
- **THEN** nothing receives it, neither the terminal nor the document behind it, and the document hears that the drag was not taken

#### Scenario: The clipboard
- **WHEN** a running document writes to the clipboard or reads it without a click or key press in it
- **THEN** the clipboard keeps its content and the document learns nothing of it

### Requirement: Rendered Documents Are Inert
A client SHALL render a Markdown or HTML document without executing any script, event handler attribute or `javascript:` URL in it, without frames, objects, embedded documents or forms, and without loading anything over the network or from Splitty's own service: images SHALL show only from `data:` URLs. Only an HTML file that runs (see `viewer-panes`, Running A Document) is exempt, while it runs, and "Running Documents Are Isolated" applies to it instead. The rendered document SHALL stay inside its pane: its styles SHALL apply only within the rendered document, and nothing it positions SHALL cover anything outside the pane. A link SHALL open an `http:` or `https:` URL through the external opener, a relative link the named file in a viewer pane, and a link to an anchor the position within the document; any other link SHALL do nothing.

#### Scenario: A script in an HTML report
- **WHEN** a viewer pane renders an HTML file holding `<script>`, an `onerror` attribute and a `javascript:` link
- **THEN** no script runs and the link does nothing when clicked

#### Scenario: An image from the server's origin
- **WHEN** a Markdown document holds `![x](/api/mux/state)` or `![x](http://127.0.0.1:9800/api/mux/state)`
- **THEN** the window sends no request for it and shows the image's alt text

#### Scenario: A load hidden in a style
- **WHEN** an HTML document's style sheet or `style` attribute holds `background: var(--x, url(/api/mux/state))` or a `url()` spelled with CSS escapes inside `var()`
- **THEN** the window sends no request for it

#### Scenario: An overlay
- **WHEN** an HTML document holds an element with `position: fixed` covering the whole viewport
- **THEN** that element stays inside the viewer pane, and the rest of the window remains usable

#### Scenario: A link to a website
- **WHEN** the user clicks an `https:` link in a rendered document
- **THEN** the system browser opens it, and the window does not navigate
