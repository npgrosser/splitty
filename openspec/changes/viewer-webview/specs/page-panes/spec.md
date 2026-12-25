# page-panes Specification

## Purpose

A page pane shows a web page in the desktop app, above all the running application of a development server in another pane. The page is loaded from its own address by the system's web engine and gets nothing of Splitty.

## ADDED Requirements

### Requirement: Page Panes
A page pane SHALL be a viewer pane (see `viewer-panes`) whose record names a page: a `text` source without `format` whose `page` is `true` and whose `text` is the page's address. `open_viewer` SHALL name a page with the source `{"kind": "page", "address": <address>}`, and the server SHALL title the pane with the address's host, port and path and give it the working directory of its origin, the terminal pane that it was opened from. The address MUST be an absolute `http` or `https` URL with a host, without user name and password, at most 4,096 bytes long and free of whitespace, backslashes, control characters and the invisible formatting characters that a file's path must not have. The server SHALL reject an op with another address atomically and SHALL keep the address of a page in snapshots. It SHALL announce `viewer-pages-v1` in `mux.welcome.capabilities`. A client SHALL open a page pane only on a server that announced it.

Without `newPaneId`, an op whose address a page pane of the screen already names SHALL be handled as for a file that is shown already (see `viewer-panes`, Reopening A File), and the window SHALL load the page again from that address.

#### Scenario: A development server
- **WHEN** a client sends `open_viewer` with the source `{"kind": "page", "address": "http://localhost:5173/"}`
- **THEN** the new viewer pane is titled `localhost:5173`, and its record is a `text` source with that address as `text` and `page` set

#### Scenario: An address of another scheme
- **WHEN** `open_viewer` names the page `file:///etc/passwd`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: A window that knows no pages
- **WHEN** a window of an earlier version shows a screen with a page pane
- **THEN** the pane shows the address as text, and the rest of the screen works

### Requirement: The Address Belongs To The Pane's Machine
In a page pane, an address whose host is `localhost` or a name below it, a loopback address or the unspecified address SHALL mean the machine of the pane's server, in the record, in the pane's address field and in every message. For a pane of a host the window SHALL load such a page through the host's forward of that port, from the address and port where the forward listens on the window's computer, with protocol, path, query, fragment and a name below `localhost` unchanged. Without a forward it SHALL open one first. When that forward gets another local port, the window SHALL load the page through it anew. When the forward ends, the page SHALL stay as it is, and the window SHALL open another one only once the page needs its server again.

When a page of a host navigates to another port of `localhost`, the window SHALL NOT load it from its own machine but as a page of that port of the host.

#### Scenario: A page of a host
- **WHEN** a pane of host `vm1` shows the page `http://localhost:5173/admin` and `vm1` has no forward of port 5173
- **THEN** the window opens the forward, loads `/admin` through it, and the pane's address stays `http://localhost:5173/admin`

#### Scenario: The local port is taken
- **WHEN** the forward of port 5173 got the local port 5174
- **THEN** the page is loaded from `http://localhost:5174`, and the pane's address names port 5173

#### Scenario: A link to another service of the host
- **WHEN** the page links to `http://localhost:8080/docs` and the user follows the link
- **THEN** the pane shows `/docs` of port 8080 of `vm1`, whatever listens on port 8080 of the user's computer

### Requirement: Opening A Page
Where the server of a pane announced `viewer-pages-v1`, a window SHALL offer to open in a pane: a link in a terminal, an address of `localhost` or another of the machine's own that an agent names in its chat, and a port in the list of the host whose screen is in view. Opening them in the system browser stays as it is. A page opened from a pane SHALL be placed as a document that a program shows from there (see `viewer-panes`, Opening A Viewer), and what was typed before SHALL NOT hold it back.

The user can enter another `http` or `https` address in the pane. The record keeps the address that the pane was opened with.

#### Scenario: From a terminal
- **WHEN** a development server in terminal pane `p1` prints `http://localhost:5173/` and the user opens the link in a pane
- **THEN** the page becomes the active tab of `p1`'s slot and is loaded at once

### Requirement: Pages That Programs Open
A page that a program of a host has opened SHALL NOT be loaded, and no forward opened for it, before the user has asked for it in the pane. That answer SHALL hold for the same port of the same host until the app ends, as SHALL the user's own opening of a page there. A page that a program on the window's own computer opens SHALL be loaded at once.

#### Scenario: An agent on a host shows its application
- **WHEN** an agent on host `vm1` runs `splitty open http://localhost:5173` for the first time
- **THEN** the pane names `vm1` and the address, nothing is loaded and no port is forwarded until the user chooses to open the page

#### Scenario: The second time
- **WHEN** the user has opened that page and the agent opens `http://localhost:5173/admin`
- **THEN** the page is loaded without a question

### Requirement: Waiting For The Server
When the address of a page cannot be reached, the pane SHALL say so and SHALL try again while it is in view, at first after one second and at most every five seconds, until the page is loaded or the user enters another address. A page that has been loaded SHALL stay when its server is no longer reachable.

#### Scenario: Opened before the server listens
- **WHEN** a page is opened two seconds before its development server listens
- **THEN** the pane first says that the address does not answer, and shows the page without the user's help once the server listens

### Requirement: Page Controls
A page pane SHALL offer to go back and forward, to load the page again, to enter an address, and to open the page's current address in the system browser. A page SHALL load when its pane is first shown, SHALL keep its state while the pane is hidden, and SHALL end with its pane.

On a system without a web engine the pane SHALL show the address and offer to open it in the system browser, and SHALL load nothing.

#### Scenario: Hidden and shown again
- **WHEN** the user has filled in half of a form in a page, looks at another tab and returns
- **THEN** the form is as it was

#### Scenario: Linux
- **WHEN** a window on Linux shows a page pane
- **THEN** it shows the address, and the system browser opens it at the user's click
