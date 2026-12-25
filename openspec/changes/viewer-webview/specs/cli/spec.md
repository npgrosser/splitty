## ADDED Requirements

### Requirement: Open A Page In A Pane
`splitty open <url>` SHALL open a page pane (see `page-panes`) when its argument starts with `http://` or `https://`, or names a port of this machine without them as in `localhost:5173/admin`, and neither `--with` nor `--editor` is given, for the pane and screen and with the placement as for a file (see Open In A Viewer Pane). The address MUST name `localhost`, a name below it such as `shop.localhost`, a loopback address or the unspecified address, the last two of which the CLI SHALL write as `localhost`; any other address SHALL be refused with a usage error that names the system browser. The CLI SHALL request no address itself. It SHALL print `Opened <url> in pane <pane-id>`, or `Showing <url> in pane <pane-id>` when a page pane of the screen names the address already, and exit with status 0. A server that knows no pages SHALL be reported as needing an update.

#### Scenario: A development server
- **WHEN** a process in pane `p1` runs `splitty open http://127.0.0.1:5173/admin` or `splitty open localhost:5173/admin`
- **THEN** the page pane for `http://localhost:5173/admin` becomes the active tab of `p1`'s slot, whether or not anything listens there yet, and the command exits 0

#### Scenario: An address elsewhere
- **WHEN** a process runs `splitty open https://example.com/`
- **THEN** the command fails with a usage error, and no pane appears
