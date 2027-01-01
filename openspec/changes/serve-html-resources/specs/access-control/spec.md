## MODIFIED Requirements

### Requirement: Running Documents Are Isolated
A client SHALL run HTML scripts only under an active grant for that file in the window on the current connection. The automatic start setting does not grant permission. The isolation applies even to trusted files. A running document SHALL reach nothing but itself:

- It SHALL reach no address, on the network, on the client's machine or of Splitty's service, by any means: a load, a request, a socket, a peer connection, a form, a navigation, a connection or name lookup made ahead of time. What it is made of SHALL come from the document itself, inline or as `data:` and `blob:` URLs, and from the permitted local resources that the client has read for it. The client SHALL answer for these from its memory at the document's own private origin, each under its path below the granted directory, and SHALL answer no other file there. Scripts SHALL NOT be able to fetch them.
- The client SHALL hand it nothing besides the document and its permitted local resources, the preferred color scheme and the zoom, and SHALL act on nothing that it says.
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

#### Scenario: A document with a policy of its own
- **WHEN** a trusted document whose own content security policy allows images from `'self'` only shows a permitted local image
- **THEN** the image appears, and the document's text is what the file holds

#### Scenario: A resource that was not read
- **WHEN** a running document names an image, a script or a stylesheet of its directory that the client has not read for it
- **THEN** it gets a refusal, and no file is read for it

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

### Requirement: HTML trust
Only an explicit user decision in the window SHALL authorize scripts and local resources for the named HTML file or all HTML files under a chosen directory on its current connection. A file grant SHALL bound reads to its parent tree. A directory grant SHALL bound them to that tree. Neither may grant the filesystem root. The service SHALL verify the same regular document version without following symlinks before the client starts it. Grants SHALL expire at window or connection end. Revocation SHALL discard resources and end every affected running document in this window. A late reply SHALL NOT restore access.

The service SHALL reject absolute and network references, escapes and symlinks. Supplemental reads SHALL include only regular PNG, JPEG, GIF, WebP, WOFF, WOFF2, TTF, OTF, UTF-8 JS, MJS and CSS files, each checked against its type. A read of a single file SHALL return at most 8 MiB. A response holding several files SHALL have up to 32 references, 2 MiB per file and 4 MiB total. A version of a document SHALL get at most 128 files and 32 MiB. The names of folders SHALL NOT count for a file's type. Revocation SHALL also end a read that has begun before its next chunk. No document SHALL acquire direct filesystem or network access through a grant.

#### Scenario: An unknown document
- **WHEN** a program opens a file holding an inline script, a script source and a local image while automatic start is on
- **THEN** the pane shows an inert document and requests no local resources

#### Scenario: Trust one file
- **WHEN** the user grants one file permission and opens its neighbor
- **THEN** only the named file can use scripts and its local resources

#### Scenario: A sibling asset
- **WHEN** the user trusts a directory containing reports and resources
- **THEN** documents in its subdirectories may refer to a sibling directory in that tree, and neither a linked document nor a linked resource receives access

#### Scenario: Revocation and reconnect
- **WHEN** a user revokes trust during a supplemental read or the connection ends
- **THEN** even a running document without local resources stops, a late answer does nothing and a new connection starts without trust

#### Scenario: A single resource outside the grant
- **WHEN** a window asks for a single file by an absolute path, by a path that leaves the granted directory or through a symlink
- **THEN** the service returns no byte of it
