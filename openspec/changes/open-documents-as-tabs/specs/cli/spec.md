## MODIFIED Requirements

### Requirement: Open In A Viewer Pane
`splitty open <path>` SHALL show an existing regular file in a viewer pane when neither `--with` nor `--editor` is given (see `viewer-panes`). The CLI SHALL resolve the path against its current directory, following symbolic links, refuse anything but a regular file and a file over 8 MiB with a usage error, and submit `open_viewer` without `newPaneId` through the mux operation endpoint (see `control-api`) for the pane and screen given by `--pane` and `--screen`, else by `SPLITTY_PANE_ID` and `SPLITTY_SCREEN_ID`, with `placement` `tab`, or `right` with `--split`. It SHALL accept `--tab`, which names the default, and refuse it together with `--split`. It SHALL ask for no confirmation and wait for no window, print `Opened <path> in pane <pane-id>`, or `Showing <path> in pane <pane-id>` when an existing viewer pane shows the file again, and exit with status 0. A server that does not know `open_viewer` SHALL be reported as needing an update. Under `SPLITTY_AGENT_SOCK` the command SHALL stay refused (see Scoped Administrative Commands Are Refused).

#### Scenario: A plan next to the agent
- **WHEN** a process in pane `p1` runs `splitty open PLAN.md`
- **THEN** a viewer pane showing the resolved file becomes the active tab of `p1`'s slot, and the command prints `Opened /home/me/app/PLAN.md in pane <id>` and exits 0

#### Scenario: Opened again after an edit
- **WHEN** the same process runs `splitty open PLAN.md` again while that viewer pane exists
- **THEN** no further pane appears, the existing one shows the file again, and the command prints `Showing /home/me/app/PLAN.md in pane <id>`

#### Scenario: As a tab
- **WHEN** a process in pane `p1` runs `splitty open --tab notes.txt`
- **THEN** the viewer pane becomes the active tab of `p1`'s slot, as without `--tab`

#### Scenario: Beside the terminal
- **WHEN** a process in pane `p1` runs `splitty open --split notes.txt` and no document of `p1` stands in another slot
- **THEN** the viewer pane appears to the right of `p1`

#### Scenario: A folder still goes to the editor
- **WHEN** a pane runs `splitty open src`
- **THEN** the CLI requests the folder in the client editor as before

#### Scenario: Too large
- **WHEN** a pane runs `splitty open build/app.log` for a file of 20 MiB
- **THEN** the command fails with a usage error naming the limit, and no pane appears
