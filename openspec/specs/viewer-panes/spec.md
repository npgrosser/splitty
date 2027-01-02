# viewer-panes Specification

## Purpose

Viewer panes show a file of the server's machine, or a text such as a terminal selection, inside a window next to the terminal it came from: Markdown and HTML rendered without running or loading anything, an HTML file as itself where the system has a web engine that can cut it off from everything else, other text with highlighting, and images. A process in a pane opens one with `splitty open <file>`, the window reads the document over its own connection, so it works the same on a host, and a shown file follows its changes.

## Requirements

### Requirement: Viewer Panes
A viewer pane SHALL be a pane of the role `viewer` that carries a `viewer` record and no session. The record SHALL hold the pane's document as `source`, either a file on the server's machine (`kind` `file`, with its absolute `path`, and for several pictures the absolute paths of the others as `more`) or a text the server keeps for the pane (`kind` `text`, with its `title` and, for a text to be rendered as Markdown, the `format` `markdown`); the terminal pane it was opened from as `originPaneId`, when there is one; the viewer pane it was opened from, such as a folder, as `openerPaneId`, when there is one; and a `revision` that starts at 1. The pane's title SHALL be the file's name, for several pictures that of the first with the number of the others, or the text's title, and its working directory the file's directory or, for a text, the directory given when it was opened. A window SHALL give the viewer panes it creates IDs of the form `viewer-<16 hex>`. Payload shapes are in `docs/protocol.ts`.

#### Scenario: A file document
- **WHEN** `open_viewer` shows `/home/me/app/PLAN.md` next to the terminal pane `p1`
- **THEN** the new pane has the role `viewer`, the title `PLAN.md`, the working directory `/home/me/app`, `originPaneId` `p1`, `revision` 1 and no session
- **AND** the screen holds no new session

#### Scenario: Opened from another document
- **WHEN** viewer pane `v1`, opened from terminal pane `p1`, shows a folder, and the user opens a file of it in a tab
- **THEN** the new pane has the `originPaneId` `p1` and the `openerPaneId` `v1`

#### Scenario: A text document
- **WHEN** `open_viewer` shows a text titled `Selection from claude` with `cwd` `/home/me/app`
- **THEN** the new pane has that title and the working directory `/home/me/app`

#### Scenario: A plan in Markdown
- **WHEN** `open_viewer` shows a text titled `Plan` with the `format` `markdown`
- **THEN** the pane's record holds the source with that format, and snapshots show it without the text

#### Scenario: Several pictures
- **WHEN** `open_viewer` shows the pictures `/w/a.png`, `/w/b.png` and `/w/c.png`
- **THEN** the new pane's `source` is the file `/w/a.png` with `more` `["/w/b.png", "/w/c.png"]`, its title is `a.png and 2 more`, and its working directory `/w`

### Requirement: Opening A Viewer
On the screen operation `open_viewer`, the server SHALL add a viewer pane for the op's `source` without starting a session and without any effect. With `paneId`, the pane SHALL go next to that pane: for `placement` `right` (the default), `left`, `above` or `below` as `split_pane` places a new pane next to a pane of the root layout, with the `horizontal` axis for `left` and `right`, the `vertical` axis for `above` and `below`, and before the anchor for `left` and `above`; for `tab` in the anchor's slot, in the root layout or in a floating entry, as its active pane. There it SHALL stand right after the anchor when the document is opened from what the anchor shows, which an op without `newPaneId` always means and one with it says with `beside`; otherwise it SHALL be the last pane of the slot. A window SHALL leave `beside` out for a tab that the user opens with the menu for new tabs of a group. A floating entry holds no splits, so every placement next to a pane of a floating entry SHALL add the viewer pane as `tab` does. Without `newPaneId`, every placement next to a terminal pane SHALL add the viewer pane as the last and active tab of the slot of the first viewer pane in layout order whose origin is that terminal and that stands in another slot than the terminal, when there is one, so that the documents a terminal shows share the group that they were given. Without `paneId`, the pane SHALL become the only pane of a root layout that holds no pane, or else the right child of a new `horizontal` split with sizes `[0.5, 0.5]` around the root layout. The server SHALL set `originPaneId` to `paneId` when that names a terminal pane, to that pane's own `originPaneId` when it names a viewer pane, and leave it out otherwise. It SHALL set `openerPaneId` to `paneId` when that names a viewer pane that the document is opened from in this sense, and leave it out otherwise. A `file` source's `path` MUST be absolute, MUST NOT start with `//` or hold a backslash or a `.` or `..` segment, MUST be at most 4,096 bytes long, and MUST be free of control characters and of the invisible formatting characters U+200B to U+200F, U+202A to U+202E, U+2060 to U+206F and U+FEFF; `open_viewer` SHALL name several pictures as the source `{"kind": "pictures", "paths": [...]}` with 2 to 100 different paths, each of which MUST follow these rules and end in the extension of an image that a client shows (see Showing A Document); a `text` source's `text` MUST be at most 262,144 bytes of UTF-8, its `title` 1 to 200 characters without control characters, and its `format`, when given, `markdown`; a `cwd`, when given, MUST be absolute. The server SHALL reject the op atomically when one of these fails or when `paneId` names no pane of the screen. `newPaneId` follows the identifier rules of `workspace-model`.

#### Scenario: To the right of a terminal
- **WHEN** `open_viewer` names pane `p1`, the only pane of its screen, without a placement
- **THEN** the root becomes a `horizontal` split `[slot(p1), slot(viewer pane)]` with sizes `[0.5, 0.5]`, and no session is spawned

#### Scenario: Next to the tab it is opened from
- **WHEN** a slot holds `[p1, p2]`, and `open_viewer` with `placement` `tab` and `beside` names `p1` for the document `v1`, then `p1` for `v2` and `v1` for `v3`
- **THEN** the slot holds `[p1, v2, v1, v3, p2]` with `v3` active

#### Scenario: A new tab behind the others
- **WHEN** a slot holds `[p1, v1, p2]`, and `open_viewer` with `placement` `tab` and `newPaneId`, without `beside`, names `v1`
- **THEN** the new viewer pane is the last and active tab of the slot, and it has no `openerPaneId`

#### Scenario: As a tab of a floating group
- **WHEN** `open_viewer` names pane `p4` of a floating entry with `placement` `tab`
- **THEN** the floating entry's slot holds `[p4, viewer pane]` with the viewer pane active, under the same bounds

#### Scenario: A second document of the same terminal
- **WHEN** viewer pane `v1`, opened from terminal pane `p1` through the CLI, shows `PLAN.md` to the right of `p1`, and `open_viewer` without `newPaneId` names `p1` for `notes.md`
- **THEN** the new viewer pane is the active tab of `v1`'s slot, and the root layout gains no split

#### Scenario: A document in a group that the user has made
- **WHEN** the user has dragged viewer pane `v1`, opened from terminal pane `p1`, out of `p1`'s slot to the right, and `open_viewer` without `newPaneId` names `p1` with `placement` `tab`
- **THEN** the new viewer pane is the active tab of `v1`'s slot

#### Scenario: Beside a terminal whose documents are its own tabs
- **WHEN** viewer pane `v1`, opened from terminal pane `p1`, is a tab of `p1`'s slot, and `open_viewer` without `newPaneId` names `p1` with `placement` `right`
- **THEN** the new viewer pane appears to the right of that slot

#### Scenario: Without an anchor
- **WHEN** `open_viewer` carries no `paneId` on a screen whose root is the slot `[p1]`
- **THEN** the root becomes a `horizontal` split `[slot(p1), slot(viewer pane)]`

#### Scenario: A relative path
- **WHEN** `open_viewer` carries the `file` path `docs/plan.md`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: A text over the limit
- **WHEN** `open_viewer` carries a `text` of 262,145 bytes
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: Directional placement in a floating group
- **WHEN** `open_viewer` names floating pane `p4` with `placement` `below`
- **THEN** the floating entry's slot holds `[p4, viewer pane]` with the viewer pane active, as with `tab`

#### Scenario: A path with a dot segment
- **WHEN** `open_viewer` carries the `file` path `/home/me/app/../secrets.txt`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: An unknown format
- **WHEN** `open_viewer` carries a `text` source with the `format` `html`
- **THEN** the op is rejected and the workspace is unchanged

#### Scenario: Pictures and another file
- **WHEN** `open_viewer` carries the pictures `/w/a.png` and `/w/notes.md`
- **THEN** the op is rejected and the workspace is unchanged

### Requirement: Reopening A File
When `open_viewer` without `newPaneId` carries a `file` source whose path a viewer pane of the screen already shows alone, or the same pictures in the same order as one, the server SHALL add no pane. It SHALL take the first such pane in layout order (the root layout depth first, then the floating entries), make it its slot's active pane at the place where it is, increase its `revision` by one, and, when the op's `paneId` yields an origin as for a new viewer pane, set its `originPaneId` to that origin. When `paneId` names another pane than the one shown again, its `openerPaneId` SHALL be set or left out as for a new viewer pane. When `open_viewer` without `newPaneId` carries a `text` source with `replace` set, and a viewer pane of the screen shows a text document with the same title whose origin is the origin the op yields, the server SHALL take the first such pane in layout order, replace its text with the op's, make it its slot's active pane and increase its `revision` by one; the pane's annotations stay. While a process waits for the review of that pane (see `viewer-annotations`, Waiting For A Review), the server SHALL refuse the op and change nothing. With `newPaneId`, the server SHALL add a new pane in any case.

#### Scenario: An agent opens its plan again
- **WHEN** a viewer pane `v1` of screen `s1` shows `/home/me/app/PLAN.md` with `revision` 2 in a slot whose active pane is another tab, and `open_viewer` without `newPaneId` names the same path on `s1`
- **THEN** `s1` holds no new pane, `v1` is its slot's active pane, and its `revision` is 3

#### Scenario: Another terminal opens the plan
- **WHEN** viewer pane `v1` was opened from terminal pane `p1` and `splitty open` of the same file runs in terminal pane `p2` of the same screen
- **THEN** `v1` is shown again with `originPaneId` `p2`

#### Scenario: Another document opens it
- **WHEN** viewer pane `v3` was opened from viewer pane `v2`, and the user enters the path of its file in viewer pane `v1`
- **THEN** `v3` is shown again at its place with the `openerPaneId` `v1`

#### Scenario: A window opens the same file
- **WHEN** a viewer pane shows `/home/me/app/PLAN.md` and `open_viewer` names the same path with `newPaneId` `viewer-0123456789abcdef`
- **THEN** the screen holds a second viewer pane `viewer-0123456789abcdef` for that file

#### Scenario: A revised plan
- **WHEN** viewer pane `v1` shows a text titled `Plan` opened from terminal pane `p1` and holds annotations, and `open_viewer` without `newPaneId` from `p1` carries a new text titled `Plan` with `replace` set
- **THEN** the screen holds no new pane, `v1` shows the new text with its `revision` raised by one, and it keeps its annotations

#### Scenario: Another title
- **WHEN** the same op carries the title `Notes` instead
- **THEN** a new viewer pane shows the text, and `v1` stays as it was

#### Scenario: A revision while a review is pending
- **WHEN** a process waits for the review of `v1`, and `open_viewer` from `p1` carries another text titled `Plan` with `replace` set
- **THEN** the op is refused, and `v1` keeps its text, its `revision` and the wait

#### Scenario: The same pictures again
- **WHEN** viewer pane `v1` shows the pictures `/w/a.png` and `/w/b.png`, and `open_viewer` without `newPaneId` names both again, and then `/w/a.png` alone
- **THEN** `v1` is shown again for the first op, and the second one adds a pane

### Requirement: Viewer Pane Lifetime
A viewer pane SHALL be closed, moved, stacked, floated, docked, arranged and moved to another screen by the same operations as any other pane, and SHALL keep its document, text, title, origin and revision through all of them. Closing it SHALL end no session. When its origin pane is closed, it SHALL keep its document and keep naming that origin. In daemon mode it SHALL survive a daemon restart with its document and text, and no process SHALL start for it. The server SHALL never store a file's content for a viewer pane; a `file` document is read when a window shows it.

#### Scenario: Origin closed
- **WHEN** the terminal pane `p1` is closed while a viewer pane opened from it shows a file
- **THEN** the viewer pane stays and still shows the file

#### Scenario: Daemon restart
- **WHEN** a daemon restarts while a screen holds a terminal pane and a viewer pane of a text document
- **THEN** after the restart the screen holds both panes with their IDs, the viewer pane's text can be read, and only the terminal pane's session is started

#### Scenario: Moved to another screen
- **WHEN** a viewer pane moves to another screen with `move_pane_to_screen`
- **THEN** it shows the same document there, and no session is started or ended

### Requirement: Reading A Document
A client SHALL read a viewer pane's document with `{"type":"viewer.read","requestId","paneId","offset"}` over the connection whose screen holds the pane, starting at offset 0 and then at the next offset, every later message carrying the `version` of the first answer. For a pane of several pictures the message SHALL name one by its place as `picture`, the first by 0 or by leaving it out, in every message of the read. The server SHALL answer every such message with `{"type":"viewer.chunk","requestId","offset","size","version","data","eof"}`, holding at most 1 MiB of the document as base64 and `eof` true for the last chunk; with `{"type":"viewer.unchanged","requestId","version"}` when a read at offset 0 carries an `ifVersion` equal to the document's current version; or with `{"type":"viewer.failed","requestId","code","error"}`. For a `file` document the server SHALL follow symbolic links, read only a regular file of at most 8 MiB (96 MiB for an audio or video file when the client explicitly sets `media` to true) without waiting on a FIFO or a device, and take the version from the file it opened, so that a file which changes between two chunks fails the read with `changed` rather than mixing two versions. A `text` document SHALL be read in the same way from the server's copy. The codes SHALL be `unknown_pane` (no viewer pane with that ID), `not_found`, `not_a_file`, `too_large`, `unreadable`, `changed`, `busy` (four reads of the connection are already in flight, or the connection's output has no room for the chunk) and `invalid` (a malformed message, a later chunk without `version`, or a `picture` that the document does not have). Reading SHALL change no workspace state and SHALL send nothing to other clients.

With `viewer-ranges-v1`, a client MAY request `rangeBytes` from zero to 1 MiB on one regular file of a single-file pane or one named folder child. The response SHALL describe the whole file and contain only the requested range up to its end. Zero requests metadata with empty data. Version checks apply even after a seek back to zero. A range MUST NOT select a listing, picture group, text, diff or HTML supplement. A range with `media` SHALL address only a recognized recording up to 2^53 − 1 bytes. Other ranges are for explicit local downloads up to 512 MiB. Without this capability the client SHALL omit the extension and honor the earlier limits.

#### Scenario: A file in two chunks
- **WHEN** a client reads a viewer pane's file of 1.5 MiB
- **THEN** it receives a chunk at offset 0 with 1 MiB and `eof` false, asks for offset 1,048,576 with that chunk's `version`, and receives the remaining 0.5 MiB with `eof` true

#### Scenario: Nothing changed
- **WHEN** a client reads at offset 0 with an `ifVersion` equal to the file's current version
- **THEN** the server answers `viewer.unchanged` without data

#### Scenario: Changed between two chunks
- **WHEN** the file is replaced after the first chunk of a read and the client asks for the next chunk
- **THEN** the server answers `viewer.failed` with `changed`

#### Scenario: Too large
- **WHEN** a viewer pane names a file of 9 MiB and the client makes a normal read
- **THEN** a read answers `viewer.failed` with `too_large` and no data

#### Scenario: A FIFO
- **WHEN** a viewer pane names a FIFO
- **THEN** a read answers `viewer.failed` with `not_a_file` at once

#### Scenario: The third picture
- **WHEN** a client reads a pane of three pictures at offset 0 with `picture` 2, and then one with `picture` 3
- **THEN** it receives the third picture's file for the first read, and `viewer.failed` with `invalid` for the second

#### Scenario: Seeking in a recording
- **WHEN** a client asks for metadata for a supported large recording and then a range well into the file
- **THEN** the first reply contains no recording bytes and the second contains only the requested part
- **AND** replacing the file before a later seek fails the read with `changed`

### Requirement: Keeping A Shown Document Current
For a regular file, while a viewer pane of a `file` document is shown in a visible window, the client SHALL read its document again with `ifVersion` at most every 2 seconds, or half a second after the arrival of a new version of a running document (see Running A Document), and at once when a snapshot carries a higher `revision` for it, and SHALL show a changed content in place of the old one, keeping the reading position as far as the new content allows. Of several pictures this SHALL hold for the one in view; the client MAY read others ahead once. A pane that is not shown, and every pane of a hidden window, SHALL send no reads. When a read fails, the pane SHALL say why in place of the content and offer to read again, and SHALL keep reading, so that a document that can be read again shows by itself.

#### Scenario: An agent rewrites the plan
- **WHEN** a process rewrites the file a shown viewer pane displays
- **THEN** within a few seconds the pane shows the new content

#### Scenario: Reopened from the CLI
- **WHEN** a snapshot raises the `revision` of a shown viewer pane
- **THEN** the pane reads its document at once

#### Scenario: A file that comes back
- **WHEN** the file of a shown viewer pane is deleted and written again some seconds later
- **THEN** the pane says that the file is gone, and within a few seconds of its return shows it again

### Requirement: Showing A Document
A client SHALL render a document named `.md`, `.markdown`, `.mdown`, `.html` or `.htm` of at most 2 MiB and offer to switch to its source; show PNG, JPEG, GIF, WebP and SVG images as images; show PDFs as inert pages and audio and video files with playback controls where a compatible system engine is available, with an explicit fallback otherwise; show unified and Git patches in .diff and .patch files as diffs with their source available, falling back to source for unrecognized text; show other documents whose first 8 KiB hold no NUL byte as text with line numbers and syntax highlighting chosen by the file's name; show any other document as a notice with its size and without its content; show a `text` document with the `format` `markdown` as a rendered Markdown document; and show any other `text` document as plain text. Rendering follows "Rendered Documents Are Inert" of `access-control`. Where the system has a web engine, a trusted HTML file runs with its scripts instead ("Running A Document").

Audio and video SHALL start paused. On a range-capable host, the player SHALL load only metadata until playback is requested, then fetch bounded ranges on demand for playback and seeking. Hiding or replacing a player SHALL end playback and prevent further reads by that player. Buffering and codec availability depend on the platform.

#### Scenario: A Markdown plan
- **WHEN** a viewer pane shows `PLAN.md`
- **THEN** the window shows the rendered Markdown and offers its source

#### Scenario: A binary file
- **WHEN** a viewer pane shows a compiled program
- **THEN** the window shows its size and none of its bytes

#### Scenario: A plan from an agent
- **WHEN** a viewer pane shows a text with the `format` `markdown`
- **THEN** the window shows the rendered Markdown and offers its source, and annotations work in both views

#### Scenario: A terminal selection
- **WHEN** a viewer pane shows a terminal selection, a text without a format, that holds Markdown
- **THEN** the window shows it as plain text

#### Scenario: Preview a recording
- **WHEN** a compatible desktop opens an MP4 recording of 56 MiB on an updated host
- **THEN** it can play and seek within the version read from that host

#### Scenario: Inspect a PDF
- **WHEN** a user turns to the second page of a PDF
- **THEN** the viewer shows that page without running document scripts

#### Scenario: An emailed patch
- **WHEN** a terminal opens a .patch file with a mail header and unified hunks in two files outside a repository
- **THEN** the viewer offers both files and shows additions and deletions with their original line numbers, in unified and side-by-side views

#### Scenario: A malformed diff
- **WHEN** a .diff file contains an incomplete hunk
- **THEN** its full source remains readable

#### Scenario: Inspect a recording without playing it
- **WHEN** a window shows an audio or video file on a range-capable host and the user has not started playback
- **THEN** the window presents a paused player or an explicit fallback without fetching the recording

### Requirement: Viewer Capability
The server SHALL announce `viewer-v1` in `mux.welcome.capabilities`. A client SHALL offer to open viewer panes on a server's screens, and SHALL build a pane of the role `viewer` as a viewer pane, only when that server announced it. A client SHALL never start a terminal session for a pane of the role `viewer`; when its record is missing or malformed, the pane SHALL say that it cannot be shown.

#### Scenario: Host without viewers
- **WHEN** a window shows a screen of a host whose daemon does not announce `viewer-v1`
- **THEN** the window offers no "Open Selection in Viewer" for that host's terminal panes

### Requirement: Terminal Selection In A Viewer
While a terminal pane of a server that announced `viewer-v1` holds a selection, its context menu SHALL offer to open the selection in a viewer. Choosing it SHALL send `open_viewer` with a `newPaneId`, the terminal pane as anchor and `placement` `right`, and a `text` source holding the selection with trailing whitespace removed from every line, titled after the terminal pane's title, with the terminal's last known working directory as `cwd`. A selection of more than 262,144 bytes SHALL be refused with a notice, and nothing SHALL be sent.

#### Scenario: An agent's answer
- **WHEN** the user selects an agent's answer in a terminal pane and chooses "Open Selection in Viewer"
- **THEN** a viewer pane to the right of the terminal shows the selected text, and its origin is that terminal

#### Scenario: Nothing selected
- **WHEN** the terminal pane holds no selection
- **THEN** its context menu offers no "Open Selection in Viewer"

### Requirement: Document Text Outside Snapshots
The text of a `text` document SHALL appear in no `mux.screen_snapshot` and no control API answer; the server SHALL send it only in `viewer.chunk` answers to the client connection that read it. The record SHALL otherwise appear in snapshots as it is.

#### Scenario: Snapshot of a screen with a text document
- **WHEN** a client resyncs a screen that holds a viewer pane of a text document
- **THEN** the snapshot carries the pane's `viewer` record with the source's `kind` and `title` but without its `text`

### Requirement: Running A Document
On a connection supporting HTML trust, where the system has a web engine that the client can hold to "Running Documents Are Isolated" of `access-control`, a trusted file named `.html` or `.htm` SHALL run in its pane with its scripts, also one that is too large to be rendered and one of a host. Elsewhere the client SHALL offer nothing of this.

The following rules apply only to trusted files with a verified document version. With the setting `viewer.runHtml` (see `settings`), a document SHALL run by itself when its pane is first in sight: shown in a visible window, not behind another tab and not on another screen. It SHALL start in the rendered view instead while a process waits for its review (see `viewer-annotations`, Waiting For A Review) or while it has open annotations. The rendered view, or the source of a file that is too large for it, SHALL stay in place until the engine has something to show, and SHALL stay for good when the engine cannot start a document that nobody has asked for. Without the setting a document SHALL start in the rendered view. In each of these cases the pane SHALL offer to run it. Turning the setting off SHALL end the documents that run by themselves.

A document that starts by itself SHALL NOT take the keyboard from where the user has it. It gets it only as what its pane shows, if that pane has it.

At most 8 documents SHALL run by themselves in a window at once. One more in sight SHALL end the one that has been out of sight for longest, and SHALL stay in the rendered view while all of them are in sight. One that has been ended so SHALL run again from its beginning when it is next in sight. A document that the user has run is not ended for another one.

Opening the comments of a running document SHALL show its rendered view, where passages can be marked, and so SHALL a process that begins to wait for its review. The document SHALL keep its state behind it, and the pane SHALL offer the way back. Closing the comments SHALL lead back as well, if opening them has led away and no process has begun to wait for a review since.

Only what the pane has read from the file that it names SHALL run in it. The user's choice between the running document and the rendered view SHALL count for one document in one pane of one window. It SHALL NOT be stored or sent to the service. A document SHALL be loaded at the size that its pane has, so that one that measures itself while it loads fits.

A new version of the document SHALL run in place of the old one, at the same reading position while the document still has it. The client SHALL hand it over only once a read that began half a second or more after its arrival has found the file unchanged. Where the old version ended with `</html>` and the new one does not, that read SHALL have begun 5 seconds after the arrival. A file that does not come to rest SHALL be shown all the same: the first version that arrives 5 seconds after the first one of those that were held back is handed over, unless it lacks that end. A read that a write has interrupted SHALL leave the running document in place, and so SHALL content that is no text until it has come to rest in the same way; then the document SHALL end, and the next one that can be shown SHALL start by itself as the first one does. A document that has ended by itself SHALL take each version at once. While the document cannot be read for another reason, the pane SHALL say so as for any other, and the next version that can be read SHALL run there again without being asked. When a document ends by itself, its pane SHALL say so and offer to run it again.

#### Scenario: A report of an agent
- **WHEN** an agent runs `splitty open report.html` in a trusted directory and the pane comes to the front
- **THEN** the pane shows the rendered report until the engine has loaded it, and then the running report, without a click

#### Scenario: Out of sight
- **WHEN** a screen holds `a.html` in front and `b.html` as a tab behind it
- **THEN** only `a.html` runs, and `b.html` starts when the user chooses its tab

#### Scenario: Somebody types meanwhile
- **WHEN** the user types into a terminal while HTML files open beside it
- **THEN** every key reaches the terminal

#### Scenario: Comments and back
- **WHEN** the user has filled in a field of a running document, opens the comments, marks a passage and chooses to see the page again
- **THEN** the rendered view was there to mark the passage in, and the page appears with the field filled in

#### Scenario: A review
- **WHEN** a process runs `splitty review report.html`
- **THEN** the pane shows the rendered view and offers to run the document, or, if it runs already, to show the page

#### Scenario: A document with open annotations
- **WHEN** a pane whose HTML file has an open annotation is first in sight
- **THEN** it starts in the rendered view

#### Scenario: Switched off
- **WHEN** the user turns `viewer.runHtml` off while a document runs by itself
- **THEN** its pane shows the rendered view and offers to run it

#### Scenario: One document too many
- **WHEN** 8 documents run by themselves, 7 of them behind other tabs, and another one comes in sight
- **THEN** it runs, and the one that has been out of sight for longest has ended

#### Scenario: A file that is written in steps
- **WHEN** a program writes a running document anew in parts, a tenth of a second apart
- **THEN** the pane shows the old version until the last part is there, and then the whole new one

#### Scenario: A file that is filled later
- **WHEN** a program replaces the file of a running document by zeros and writes the new document into it a second later
- **THEN** the new document runs without a click

#### Scenario: A review that begins during comments
- **WHEN** a process begins to wait for the review of a running document whose comments are open, and the user closes them
- **THEN** the pane still shows the rendered view, and the way back to the page

#### Scenario: A chart that fits itself to the window
- **WHEN** a script of a document reads `innerWidth` and `innerHeight` while the document loads
- **THEN** it gets the size of the document's place in the pane

#### Scenario: A report that is written again
- **WHEN** the file of a running document changes while the user has scrolled down in it
- **THEN** the new version runs in the pane at the same position

#### Scenario: A report that is built again
- **WHEN** a build removes the file of a running document and writes a new one some seconds later
- **THEN** the pane says that the file is gone, and then the new version runs in it

#### Scenario: Another file in the pane
- **WHEN** a pane with a running document is reused for another HTML file
- **THEN** the running document ends, and the other file starts as in a new pane

#### Scenario: A report with a large library
- **WHEN** a viewer pane shows an HTML file of 5 MiB
- **THEN** the pane shows its source until it runs

#### Scenario: A document that ends
- **WHEN** the process of a running document ends unexpectedly
- **THEN** the pane says so and offers to run the document again, and the rest of the window is not affected

### Requirement: A Document Comes To The Front
When a screen snapshot brings a viewer pane that the screen did not have, or a higher `revision` of one, and the pane is its slot's active pane, the window that holds the screen SHALL show it as the tab of that slot, also while it shows another screen. The keyboard SHALL move to the document only when it was in the pane that the document covers. The first snapshot of a screen after the window opened it SHALL bring nothing to the front. When a host that was lost is connected again, the window SHALL compare the first snapshot of each of its screens with the last one before the loss.

The document SHALL stay behind the pane in front when that is

- a pane that the user writes in, be it in its terminal, in the chat over it or in the notes of a document,
- a terminal pane other than the document's origin, or
- a viewer pane whose review a process waits for (see `viewer-annotations`, Waiting For A Review),

and its tab SHALL carry a mark until the document was in front, also when it moves to another screen meanwhile. The user writes in a pane for 5 seconds after typing or deleting a character there, and no longer once Enter was pressed. A field that the window has open over its panes SHALL keep the keyboard when a document arrives.

When the server has accepted the user's answer to a waiting review, the window SHALL show the terminal pane that the document was opened from again, if the document covers it as a tab of the same slot. The keyboard SHALL go to that terminal only when it was in the document. When the pane with the keyboard goes, the keyboard SHALL go to the pane that its slot shows then, if the slot is still there.

#### Scenario: An agent shows its plan
- **WHEN** the window shows terminal pane `p1` with the keyboard, nobody has typed for a minute, and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** the window shows the plan in place of `p1`, and the keyboard is in the plan

#### Scenario: A plan in another group
- **WHEN** the plan arrives in a slot beside `p1`, which has the keyboard
- **THEN** the window shows the plan in that slot, and the keyboard stays in `p1`

#### Scenario: While a line is written
- **WHEN** the user is typing a line into `p1` and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** `p1` stays in front with the keyboard, and the tab of the plan has a mark until the user chooses it

#### Scenario: The user runs the command
- **WHEN** the user types `splitty open PLAN.md` into `p1` and presses Enter
- **THEN** the window shows the plan

#### Scenario: An agent behind another terminal
- **WHEN** the terminal panes `p1` and `p2` are tabs of one slot with `p2` in front, and an agent in `p1` runs `splitty open PLAN.md`
- **THEN** `p2` stays in front, and the tab of the plan has a mark

#### Scenario: Shown again
- **WHEN** the plan is a tab behind `p1` and `splitty open PLAN.md` runs in `p1` again
- **THEN** the window shows the plan

#### Scenario: The review is answered
- **WHEN** an agent in `p1` waits for the review of its plan, which covers `p1`, and the user approves the plan
- **THEN** the window shows `p1` again

#### Scenario: The user has gone on
- **WHEN** the user approves the plan that covers `p1` and types into `p2` beside it before the server has answered
- **THEN** the window shows `p1` again, and the keyboard stays in `p2`

#### Scenario: A document beside other terminals is closed
- **WHEN** the plan covers `p2` in the right one of two groups, has the keyboard and is closed
- **THEN** the window shows `p2` with the keyboard

#### Scenario: Shown while the host is away
- **WHEN** an agent in `p1` runs `splitty open PLAN.md` while the window has lost its host, and the host is connected again
- **THEN** the window shows the plan in place of `p1`

### Requirement: Leafing Through Pictures
Of several pictures a pane SHALL show one at a time, at first the first one, and SHALL say its name and its place among them. The user SHALL be able to go to the one before and the one after with a click and, while the pane has the keyboard, with the Left and Right keys; the last picture leads to the first and the first to the last. A picture over the whole window that was opened from such a pane SHALL lead through the same pictures, and the pane SHALL show the one it was left at. Which picture is in view belongs to the window: it SHALL change no workspace state. When the pane is opened again, it SHALL stay at its picture. A picture that cannot be read SHALL say so in its place and SHALL NOT keep the user from the others.

#### Scenario: Screenshots of a trial
- **WHEN** a pane shows the first of three pictures and the user presses Right three times
- **THEN** it shows the second, the third and the first picture

#### Scenario: One of them is gone
- **WHEN** the second of three pictures has been deleted and the user goes from the first one to the next, twice
- **THEN** the pane first says that the file no longer exists, and then shows the third picture

#### Scenario: Two windows
- **WHEN** two windows show the same pane and the user goes on in one of them
- **THEN** the other one keeps its picture

### Requirement: Saving a Shown Picture
The user SHALL be able to save the picture that a viewer pane shows to a place of their choice on the computer the window runs on, with the content the pane has read and the file's name as the suggestion, and to copy it where the desktop's clipboard takes pictures. A picture without pixels, such as an SVG, can only be saved.

#### Scenario: One of several pictures
- **WHEN** a pane shows the second of three pictures and the user saves it
- **THEN** the suggested name and the content are those of the second picture

### Requirement: File location
The desktop SHALL let users copy the current file path and open an absolute or sibling path on the same host without executing a shell command.

#### Scenario: A remote sibling
- **WHEN** a user enters a relative file name in a remote file viewer
- **THEN** the window opens it relative to the shown file on that host and preserves the original review

### Requirement: Source text clipboard
A source viewer SHALL copy selected document text without line numbers, preserving tabs and logical line breaks. Selecting the whole document SHALL include offscreen rows. A replacement document SHALL discard the old text selection.

#### Scenario: Copy from a long source file
- **WHEN** a reader selects all and copies a file that extends below the visible pane
- **THEN** the clipboard holds its complete normalized source, including blank lines and any final newline

### Requirement: Repository diffs
A server SHALL announce `viewer-diffs-v1` for `open_viewer` with source `kind: diff`, absolute `directory`, optional `staged` or `base` as in docs/protocol.ts. It SHALL keep just the comparison in a text record with a `diff` field. A terminal's Review Changes action SHALL ask its own server for the unstaged changes in its folder only with this capability. Identical comparisons on one Screen SHALL reopen as files do.

#### Scenario: Another host
- **WHEN** a user opens changes from a terminal on a host
- **THEN** only that host receives the request and a repeated request reuses the same viewer and its threads

#### Scenario: An old host
- **WHEN** the server lacks the capability
- **THEN** the window requests an update and sends no diff operation

### Requirement: Reading diffs
A comparison SHALL use versioned viewer reads on its own connection. It SHALL show Working Tree against Index, Index against HEAD for staged, or Working Tree against a named commit for base, with untracked names separately for Working Tree. The window SHALL offer the file list and both patch views, distinguish an empty result from an error and support refreshing. No diff content SHALL be persisted apart from annotations.

#### Scenario: A changed comparison
- **WHEN** the working tree changes after the first chunk
- **THEN** the next chunk fails with changed and a fresh read can show the new diff

### Requirement: HTML resource supplement
With `viewer-html-assets-v1` the window SHALL verify each trusted HTML file version by a separate `viewer.read.htmlAssets` read giving the exact document path, documentVersion, directory root and static relative sources, even when empty. The service SHALL return a versioned chunked JSON map of permitted sources to base64 bytes. A running document MAY use relative script sources and stylesheets, raster images and fonts referenced in CSS. The source and its annotation and review versions SHALL remain unchanged.

With `viewer-html-assets-v2` the window SHALL verify the document with empty sources and then read each resource by itself: `htmlAssets.file` names one relative source and the most bytes to return, and the answer SHALL be the file's bytes in the chunks and with the version of an ordinary file, also `viewer.unchanged` for `ifVersion`. Every chunk SHALL verify the document's version again. The refusal of one resource SHALL NOT keep the document from running. The document SHALL start once each of its resources is there or refused. For a new version of the document the window SHALL transfer only those again that have changed. The pane SHALL name the resources that are missing and why. A host without this capability SHALL be asked for the map.

Without either capability HTML SHALL stay inert.

#### Scenario: An older host
- **WHEN** the host lacks support for HTML resources
- **THEN** the window reads only the document and shows it without running scripts

#### Scenario: A local report
- **WHEN** a trusted report links a script and a stylesheet containing a relative font reference, and also a missing image
- **THEN** the running view receives the script, stylesheet and font, the pane names the missing image, and the source still contains the original references

#### Scenario: A replaced file
- **WHEN** the HTML version changes before its supplement is read
- **THEN** the service rejects the read and the pane does not start that version

#### Scenario: A report with many screenshots
- **WHEN** a trusted report on a host with `viewer-html-assets-v2` shows 13 images of 600 KiB each
- **THEN** all of them appear

#### Scenario: One file too many
- **WHEN** a report's resources exceed what one document may hold
- **THEN** it runs with those that fit, and the pane names the others with the limit

#### Scenario: A report that is edited
- **WHEN** the text of a running report changes and its images do not
- **THEN** the new version runs with the images that the window already has, after the service has confirmed their versions

### Requirement: Browsing a folder
A window MAY open a folder as a single-path file pane. On `not_a_file` with `viewer-folders-v1` it SHALL request a listing with `viewer.read.browse` on that pane's connection. Only panes naming a directory may use this extension. Each request SHALL name an absolute viewer path as its directory and optionally one child name for a regular file preview. The service SHALL return at most 2,048 entries in a single bounded JSON document with an indication of missing entries, or versioned file chunks under the ordinary 8 MiB limit, as in Reading A Document. No HTML supplement may accompany the request. Media requires the range extension. Payload shapes are in `docs/protocol.ts`.

Navigation, refresh and preview selection SHALL belong to the window. Only an explicit open SHALL create a viewer tab or a terminal, on the same Screen, with the displayed directory as the new terminal's working directory. Reconnection or a new revision SHALL start again at the pane's original path and discard previous requests.

The open preview SHALL retain its own file path and content across navigation and filtering until dismissed or replaced. Opening the preview in a tab and saving a copy SHALL refer to that file. Refresh SHALL reread the folder and revalidate the preview at its own path. It SHALL preserve the reading position for unchanged content and show changed content in place. If the file cannot be read, the window SHALL identify the last loaded copy as stale and keep it available for explicit local saving.

A recording preview MAY use `viewer-ranges-v1` and `media` together for one named child. Its reads SHALL refer to the selected recording across directory changes. With that extension an explicit download MAY copy a regular file to a new local file in checked ranges. It SHALL publish only a complete single version and never overwrite an existing destination. No host path may choose a local destination.

#### Scenario: Browsing on a host
- **WHEN** the user opens a folder, enters a child folder and previews two files on a host
- **THEN** one viewer pane suffices and only the latest selection is shown even if an earlier reply arrives late
- **AND** opening a file creates a separate tab and opening a terminal starts it in that child folder on the host

#### Scenario: A large folder
- **WHEN** a directory has more entries than the bound
- **THEN** one bounded listing shows that some entries were omitted

#### Scenario: An older service
- **WHEN** the connection lacks `viewer-folders-v1`
- **THEN** no browse request is sent and regular file reads still work

#### Scenario: Keep a document while browsing
- **WHEN** a reader previews a file and navigates to another folder containing a file with the same name
- **THEN** the original preview remains, the file action opens the original path and the terminal action uses the new directory

#### Scenario: Refresh a missing file
- **WHEN** a refresh cannot read the previously loaded file
- **THEN** its last complete bytes remain available to save with a visible warning until the preview is closed, replaced or successfully revalidated

#### Scenario: Download a large folder entry
- **WHEN** a user selects a large file and then chooses a new local destination
- **THEN** only the explicit download transfers the full contents, and interruption or a change of version leaves no partial destination

### Requirement: Changes Since The Last Commit
A server SHALL announce `viewer-changes-v1` for `viewer.read` with `changes` on a pane of one file or folder. Without `browse` the read SHALL compare the pane's file, with a `browse` that names a child that file, and with a `browse` of a directory alone the files below it. The comparison SHALL be between the working tree and the last commit, staged and unstaged changes together, in the repository that holds the file after following links. A file's answer SHALL be its status (`unchanged`, `modified`, `new`, `deleted` or `conflicted`) and, when it is modified, deleted or conflicted, its unified patch unless that exceeds 2 MiB. A folder's answer SHALL be the relative paths and statuses of at most 2,048 changed files with an indication of missing ones. A renamed file SHALL be a deleted and a new one. Ignored files SHALL count as unchanged. Payload shapes are in `docs/protocol.ts`.

With `documentVersion` the answer SHALL describe exactly that version of the file or fail with `changed`. On a repeated read with `ifVersion` the server SHALL answer `viewer.unchanged` without running Git while neither the file nor what the comparison depends on has changed. Outside a repository the read SHALL fail with `not_a_repository`.

A window SHALL ask only a service that announces the capability, beside the reads of the document and without delaying them. It SHALL mark the changed lines of the source and the changed entries of a folder, offer a changed file's patch as a further view of the document, and offer the changed files below a folder as a list that includes deleted ones. A failed comparison SHALL be distinguishable from an unchanged file. A comment on a line of the patch SHALL be a comment on that line of the file.

#### Scenario: An uncommitted edit
- **WHEN** a shown file has a staged and a further unstaged edit
- **THEN** the source marks the lines of both, and the file's changes show both against the last commit

#### Scenario: The edit is committed
- **WHEN** the changes of a shown file are committed in a terminal
- **THEN** the marks disappear within a few seconds although the file has not changed

#### Scenario: A file written during the comparison
- **WHEN** the file changes after the window has read it and before its changes are compared
- **THEN** the read fails with `changed`, and the window compares the new version once it shows that

#### Scenario: Going through the changed files
- **WHEN** a folder holds a modified file in a subfolder and a deleted file, and the user lists the changed files
- **THEN** both are offered without entering the subfolder, and the deleted file shows its removed lines

#### Scenario: An unusual name
- **WHEN** the changed file's name holds characters of a Git path pattern
- **THEN** only this file is compared

#### Scenario: An older service
- **WHEN** the connection lacks `viewer-changes-v1`
- **THEN** no comparison is requested and documents and folders work as before

### Requirement: Opening A File At A Place
When the user follows a link that names lines or a heading of a file, the window of the click SHALL show that place in the pane that opens for it on the Screen of the link, once it has read the file, also when that Screen has a pane for the file already. It SHALL read the file again before it shows a place in a pane that is shown again. The place SHALL come into sight in what the pane shows of the file: the rendered Markdown; the source, where its lines SHALL also be chosen; the diff or the changes, compared with the version that was read, and the source where these do not hold it; or the text being edited, where the cursor SHALL go there. A line beyond the end SHALL lead to the last one. A heading SHALL be found by the name that GitHub gives it, regardless of case, and in Markdown only. A place that is not there, and one in a rendered HTML document, SHALL leave the document where it is. A place SHALL be given up when the user follows another link to a file or to a place, and when the pane has not shown it within 30 seconds. Other windows, and panes for the file on other Screens, SHALL NOT move.

#### Scenario: A line of a source file
- **WHEN** the user follows a link to `/srv/src/main.rs:120`
- **THEN** the viewer pane shows line 120 of that file and has it chosen

#### Scenario: A heading of a file that is open
- **WHEN** a hidden tab shows `/srv/plan.md`, an agent has added the heading `## The goal` since, and the user follows a link to `plan.md#the-goal`
- **THEN** the tab comes to the front and shows that heading

#### Scenario: Another link before the pane is in sight
- **WHEN** the file of a link to `a.rs:120` has been read behind another tab, the user follows a link to `b.rs:5` and then chooses the tab of `a.rs`
- **THEN** that tab shows the file where it was

#### Scenario: A file without the heading
- **WHEN** the user follows a link to `plan.md#nowhere`
- **THEN** the file opens at its beginning

### Requirement: The Folder Of A Pane
Where a command is about the folder of a pane, that SHALL be the one that the pane shows: the folder that an explorer lists, the folder of a file, the one whose changes a review shows, and the one in which the agent of a chat works. For a terminal it SHALL be its working directory.

#### Scenario: An explorer that has gone elsewhere
- **WHEN** an explorer was opened at `/srv/shop`, lists `/srv/shop/web` now, and the user runs *Review Changes* with the focus in it
- **THEN** the review is that of the repository that holds `/srv/shop/web`

#### Scenario: An agent in a worktree
- **WHEN** the agent of a chat works in a worktree, its shell started in the main checkout, and the user runs *Review Changes* or *File Explorer* in the chat
- **THEN** the review and the explorer show the worktree

### Requirement: Commands For Files
A window SHALL offer as commands to open an explorer in the folder of the focused pane and to compare the changes there with a branch or worktree of the user's choice. A review and the marks of an explorer SHALL change to the branch that was chosen, and from any other pane the review against it SHALL open. A worktree SHALL open in a review of its own. A list to choose from SHALL be about the folder for which it was opened. Where a review or an explorer shows another one by the choice, nothing SHALL change.

It SHALL also offer as commands what an explorer does with files: make a file or a folder, rename, download, upload and list only changed files. These SHALL act in the explorer that has the focus. Without one they SHALL act in the only explorer in view, and where there are several they SHALL do nothing but ask for a choice. Each SHALL do what the control in the explorer does, with the same questions. Where it cannot be carried out, the window SHALL say why and change nothing. The command that finds something in the focused pane SHALL filter the list of an explorer, and search the text of a file that is being edited.

One more SHALL take back the last move or new name of the window, as the button in its notice does. That SHALL be known until the window closes, and to take it back SHALL itself count as one. It SHALL need an explorer of the same machine in the window, which does not have to be in view.

#### Scenario: From the terminal beside it
- **WHEN** a terminal has the focus, one explorer is in view, and the user runs *New Folder…*
- **THEN** that explorer asks for the name, and the terminal gets no input

#### Scenario: Two explorers in view
- **WHEN** a terminal has the focus, two explorers are in view, and the user runs *Download*
- **THEN** nothing is downloaded and the window asks for a click into one of them

#### Scenario: Compare from a chat
- **WHEN** the user runs *Compare with Branch or Worktree…* in the chat of an agent and chooses `develop`
- **THEN** the review shows what the branch in the folder of the agent has changed since it left `develop`

#### Scenario: Take back later
- **WHEN** the notice of a move has gone and the user runs *Undo Move or Rename* twice
- **THEN** the entries are back after the first time and moved again after the second

#### Scenario: Take back without a folder in view
- **WHEN** the user runs *Undo Move or Rename* after they have closed every explorer of that machine
- **THEN** the window asks them to open a folder there, and after that the command still takes the move back

### Requirement: Recent Files
A window SHALL list the files it has shown of the focused pane's machine, in a file pane or in the preview of a folder, the latest first and at most 50 of each machine. A file SHALL count again when it comes back into view or its pane gets the focus, and not when it is only read again. In a folder pane a chosen file SHALL appear in the preview, with its folder in the list. From any other pane it SHALL open as in Opening A Viewer. The list SHALL last only as long as the application runs.

#### Scenario: From a folder
- **WHEN** a folder pane previews `/srv/b.md` and the user chooses `/srv/src/main.rs`
- **THEN** the same pane previews that file and lists `/srv/src`, and no other pane opens

#### Scenario: From a terminal
- **WHEN** a terminal has the focus and the user chooses a file that a pane of the screen shows
- **THEN** that pane comes forward and no second one opens

#### Scenario: A file that stays open
- **WHEN** the user looks at one file after another, and the first one is read again meanwhile
- **THEN** the order of the files stays

#### Scenario: Files of a host
- **WHEN** the focus goes from a local pane to one of a host
- **THEN** the list has the files of that host alone

#### Scenario: A file that could not be read
- **WHEN** a pane was opened for a file that does not exist
- **THEN** the list does not have it
