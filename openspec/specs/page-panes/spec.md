# page-panes Specification

## Purpose
A page pane shows a web page in the desktop app, above all the running application of a development server in another pane. The page is loaded from its own address by the system's web engine and gets nothing of Splitty.

## Requirements

### Requirement: Page Panes
A page pane SHALL be a viewer pane (see `viewer-panes`) whose record names a page: a `text` source without `format` whose `page` is `true` and whose `text` is the page's address. `open_viewer` SHALL name a page with the source `{"kind": "page", "address": <address>}`, and the server SHALL title the pane with the address's host, port and path and give it the working directory of its origin, the terminal pane that it was opened from. The address MUST be an absolute `http` or `https` URL whose host is a name of ASCII letters, digits, `-`, `_` and `.` or an IP address, with a port from 1 to 65535 or none, without user name and password, at most 4,096 bytes long and free of whitespace, backslashes, control characters and the invisible formatting characters that a file's path must not have. The server SHALL reject an op with another address atomically. It SHALL keep the address of a page in the snapshots for windows, and SHALL leave it out of the control API's answers, where the title names the page (see `access-control`, Viewer Documents Stay With Their Connection). It SHALL announce `viewer-pages-v1` in `mux.welcome.capabilities`. A client SHALL open a page pane only on a server that announced it. Where a record names an address that the client cannot read, the pane SHALL say so and load nothing.

Without `newPaneId`, an op whose address a page pane of the screen already names SHALL be handled as for a file that is shown already (see `viewer-panes`, Reopening A File), and the window SHALL load the page again from that address. The server SHALL keep an address without a path with the path `/`, so that both ways to write it name one page.

#### Scenario: A development server
- **WHEN** a client sends `open_viewer` with the source `{"kind": "page", "address": "http://localhost:5173/"}`
- **THEN** the new viewer pane is titled `localhost:5173`, and its record is a `text` source with that address as `text` and `page` set

#### Scenario: The same server without a slash
- **WHEN** a screen shows the page `http://localhost:5173/` and `splitty open http://localhost:5173` runs in it
- **THEN** the same pane loads its page again, and there is no second one

#### Scenario: An address of another scheme
- **WHEN** `open_viewer` names the page `file:///etc/passwd`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: A window that knows no pages
- **WHEN** a window of an earlier version shows a screen with a page pane
- **THEN** the pane shows the address as text, and the rest of the screen works

#### Scenario: An address with a token
- **WHEN** a pane shows the page `http://localhost:8888/lab?token=abc` and a process in another pane sends `GET /api/mux/state` over the owner control socket
- **THEN** the answer holds the pane with the title `localhost:8888/lab` and without the address

### Requirement: The Address Belongs To The Pane's Machine
In a page pane, an address whose host is `localhost` or a name below it, a loopback address or the unspecified address SHALL mean the machine of the pane's server, in the record, in the pane's address field and in every message. For a pane of a host the window SHALL load such a page through the host's forward of that port, from the address and port where the forward listens on the window's computer, with protocol, path, query and fragment unchanged, and also a name below `localhost` where the forward listens on `localhost`. Where the port has none, the user's asking for the page SHALL open one first (see Pages That Programs Open).

While that forward is built anew on its local port, the page SHALL stay as it is. When the forward has ended, anything can listen at its local port, and another forward can have the same port by then. The window SHALL tell forwards apart by their `id` (see `remote-screens`, Port Forwards Through The Hub). It SHALL then end each page that may have come through the ended one, also one out of view, one that is only on its way there and one that has gone elsewhere since, and SHALL request nothing more from there. The pane SHALL say that the forward has ended, and SHALL load its page again only at the user's word (see Pages That Programs Open).

When a page of a host navigates to another port of `localhost`, the window SHALL NOT request it from its own machine, and SHALL treat it as a page of that port of the host.

#### Scenario: A page of a host
- **WHEN** a pane of host `vm1` shows the page `http://localhost:5173/admin` and `vm1` has no forward of port 5173
- **THEN** the window opens the forward, loads `/admin` through it, and the pane's address stays `http://localhost:5173/admin`

#### Scenario: The local port is taken
- **WHEN** the forward of port 5173 got the local port 5174
- **THEN** the page is loaded from `http://localhost:5174`, and the pane's address names port 5173

#### Scenario: A link to another service of the host
- **WHEN** the page links to `http://localhost:8080/docs` and the user follows the link
- **THEN** the pane shows `/docs` of port 8080 of `vm1`, and whatever listens on port 8080 of the user's computer gets no request

#### Scenario: The forward is stopped
- **WHEN** the user stops the forward of port 5173, whose local port was 5174, and another program then listens on port 5174
- **THEN** the page has ended, this program gets no request and no cookie of the page, and the pane offers to open the page again

### Requirement: Opening A Page
Where the server of a pane announced `viewer-pages-v1`, a window SHALL offer to open in a pane: a link in a terminal, a web address that an agent names in its chat, a port in the list of the host whose screen is in view, and an address that the user enters in the command palette. Opening them in the system browser stays as it is. A page opened from a pane SHALL be placed as a document that a program shows from there (see `viewer-panes`, Opening A Viewer), and what was typed before SHALL NOT hold it back. A port of the list and an entered address SHALL be opened from the document that has the keyboard, or else from the terminal in use.

The user can enter another `http` or `https` address in the pane. The record keeps the address that the pane was opened with.

#### Scenario: From a terminal
- **WHEN** a development server in terminal pane `p1` prints `http://localhost:5173/` and the user opens the link in a pane
- **THEN** the page becomes the active tab of `p1`'s slot and is loaded at once

#### Scenario: By its address
- **WHEN** the user enters `example.com/docs` in the command palette while terminal pane `p1` has the keyboard
- **THEN** the page `https://example.com/docs` becomes the active tab of `p1`'s slot and is loaded at once

#### Scenario: By its address beside a document
- **WHEN** a slot holds `[p1, v1, p2]`, and the user enters an address in the command palette while the document `v1` has the keyboard
- **THEN** the slot holds `[p1, v1, page, p2]` with the page active, and `v1` is active again when the page is closed

### Requirement: Pages That Programs Open
A page that a program of a host has opened SHALL NOT be loaded before the user has asked for it in the pane or has opened a page of the same server. The same SHALL hold when a page of a host goes on to another port of that host by itself, such as by a script or a redirect, or where the engine cannot tell that from a click of the user. The user SHALL be able to stay with the page instead. The same SHALL hold for a page of a server elsewhere that a program of a host has opened.

Only the user SHALL have a forward opened for a page: by opening the page, by following a link to it, or by asking for it in the pane. That SHALL count at once and for one forward, the one that the port has at that moment or gets by it, and so for every page of that port until the app or this forward ends, also when no page is left of it. Another forward of the port is another question, whether or not the window has seen the one before it end. For a server elsewhere it SHALL count until the app ends. The forwards of a local service that gives them no `id` SHALL be told apart by their ports.

A page that has been loaded MAY go to addresses elsewhere as in a browser, and come back. A page that a program on the window's own computer opens SHALL be loaded at once.

#### Scenario: An agent on a host shows its application
- **WHEN** an agent on host `vm1` runs `splitty open http://localhost:5173` for the first time
- **THEN** the pane names `vm1` and the address, nothing is loaded and no port is forwarded until the user chooses to open the page

#### Scenario: The second time
- **WHEN** the user has opened that page and the agent opens `http://localhost:5173/admin`
- **THEN** the page is loaded without a question

#### Scenario: Stopped and forwarded again
- **WHEN** the user stops the forward of port 5173 and opens another one of it, and the agent opens the page again
- **THEN** the pane asks as for the first time

#### Scenario: Gone before the page was there
- **WHEN** the user asks in the pane for the page of port 5173 and looks at another screen, and the forward for it ends and another one of the port comes before the user returns
- **THEN** the pane says that the forward has ended, and nothing is requested until the user asks for the page again

#### Scenario: A page goes on by itself
- **WHEN** the page of port 5173 redirects to `http://localhost:9000/login`, which the user has never opened
- **THEN** the pane names that address, no port is forwarded and nothing is requested there until the user chooses to open the page or to go back

#### Scenario: A login elsewhere
- **WHEN** a page of `vm1` leads to `https://accounts.example.com` and from there back to its own port
- **THEN** the pane shows both without a question

#### Scenario: A page on the web
- **WHEN** an agent on host `vm1` runs `splitty open https://example.com/docs` for the first time
- **THEN** the pane names the address and requests nothing until the user chooses to open the page, and then `https://example.com/blog` is loaded without a question

### Requirement: Waiting For The Server
When the address of a page cannot be reached, the pane SHALL say so and SHALL try again while it is in view, at first after one second and at most every five seconds, until the page is loaded or the user enters another address. It SHALL leave a server alone that has been asked and has not answered yet. A page that has been loaded SHALL stay when its server is no longer reachable.

#### Scenario: Opened before the server listens
- **WHEN** a page is opened two seconds before its development server listens
- **THEN** the pane first says that the address does not answer, and shows the page without the user's help once the server listens

### Requirement: Page Controls
A page pane SHALL offer to go back and forward, to load the page again, to enter an address, and to open the page's current address in the system browser. A page SHALL load when its pane is first shown, SHALL keep its state while the pane is hidden and while its host is away, and SHALL end with its pane.

On a system without a web engine the pane SHALL show the address and offer to open it in the system browser, and SHALL load nothing.

#### Scenario: Hidden and shown again
- **WHEN** the user has filled in half of a form in a page, looks at another tab and returns
- **THEN** the form is as it was

#### Scenario: The host comes back
- **WHEN** the connection to the host of that page is lost for a while, and returns with the forward
- **THEN** the form is as it was

#### Scenario: Linux
- **WHEN** a window on Linux shows a page pane
- **THEN** it shows the address, and the system browser opens it at the user's click
