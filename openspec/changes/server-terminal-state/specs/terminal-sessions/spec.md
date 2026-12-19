## ADDED Requirements

### Requirement: Authoritative terminal state
The service SHALL maintain the session's text grid, cursor, terminal modes and bounded history continuously. A server offering `terminal-state-v1` SHALL support `terminalState: true` on attach. At a representable boundary, send `terminal.snapshot`, binary VT frames up to 32 KiB each and `terminal.ready` at the same revision before `attached`. Otherwise use byte replay.

#### Scenario: Incomplete keeper history
- **WHEN** a keeper can only resume after the expected byte offset
- **THEN** the service declines snapshots, retains legacy replay on attach and continues delivering ordered live records

#### Scenario: Concealed text
- **WHEN** the emulator cannot preserve concealment of text on screen or in history
- **THEN** the service declines snapshots that could expose that text

#### Scenario: Output without a viewer
- **WHEN** a program updates a screen while nobody watches and an opted-in client attaches
- **THEN** the reconstructed view includes the current screen and subsequent output continues exactly once

### Requirement: Ordered terminal stream
For opted-in streams the server SHALL deliver applied dimensions and output in session capture order, including each intermediate grid with output. The snapshot dimensions and revision SHALL describe the same capture boundary.

#### Scenario: Rapid changes
- **WHEN** a program writes between two applied resizes
- **THEN** clients receive the intermediate dimensions before that output and the final dimensions afterwards

### Requirement: Background recovery
When the server offers terminal state, the native window SHALL request a fresh state on returning to a Screen, tab or window with background changes. It SHALL preserve a scrolled-back view, open search or active selection during resync. A `terminal.resync` SHALL restore only the requesting opted-in stream, at an ordered boundary without terminal input or PTY resize. An unavailable snapshot leaves the live stream running. A replacement SHALL suppress replay effects and become visible only after a matching end marker.

#### Scenario: Returning to an active program
- **WHEN** a hidden session produces output and the window shows it again at the same size
- **THEN** a supported replacement restores its screen without an extra attach or redraw signal and live output continues

#### Scenario: Returning during a synchronized update
- **WHEN** the server receives a resync request during a synchronized update
- **THEN** it continues delivering live output and defers the replacement until the update ends

## MODIFIED Requirements

### Requirement: Terminal Output Streaming
The server SHALL deliver session output only to connections currently streaming that session, meaning connections that attached it with `attach` and have not since detached or disconnected. Live output MUST be sent as binary output frames as defined in `mux-protocol` (Binary Terminal Output Frames), carrying the raw bytes exactly as read from the terminal, except status probes, which the server answers itself and removes before it buffers or sends the output (see `program-status`, Probe Removed from the Output). A negotiated snapshot uses the same binary frame format for generated terminal state, delimited by the snapshot markers.

#### Scenario: Output delivered as a binary frame
- **WHEN** the process in session `abc` writes `hello` to its terminal while a client streams `abc`
- **THEN** that client receives a binary output frame for session `abc` whose payload is `hello`

#### Scenario: Non-streaming connections receive nothing
- **WHEN** a session produces output
- **THEN** connections that have not attached that session receive no output frames for it

#### Scenario: Status probe removed
- **WHEN** the process in a streamed session writes `a`, `ESC ] 7501 ; ? BEL` and `b`
- **THEN** the client receives `ab` and no part of the probe

### Requirement: Continuous Output Capture
The server SHALL read each session's output continuously from the moment the session starts until its process exits, whether or not any connection streams the session. Output produced while no connection streams the session SHALL be appended to the scrollback buffer, title, prompt, terminal mode, virtual screen and program status tracking SHALL keep running, status probes SHALL be answered, and the session's process MUST NOT stall because no client reads its output.

#### Scenario: Output while nobody streams
- **WHEN** a session whose pane no client has open prints 10 KiB of output
- **THEN** a client that attaches afterwards without opting in receives that output in the replay

#### Scenario: Busy process without a client
- **WHEN** a process writes more output than the kernel's PTY buffer holds while no connection streams its session
- **THEN** the process keeps running and the newest output is in the scrollback buffer

#### Scenario: Modes set while nobody streams
- **WHEN** a program in a session that no connection streams enables mouse reporting and then prints more than the scrollback buffer holds
- **THEN** a client that attaches afterwards without opting in receives the sequence that enables mouse reporting ahead of the buffered output

#### Scenario: Status while nobody streams
- **WHEN** a program in a session that no connection streams writes a status probe and then reports `blocked`
- **THEN** the program reads the probe's answer, and a client that connects afterwards receives the `blocked` record right after `mux.welcome`

### Requirement: Client Handling of Session Streams
The server streams a session at most once per connection, so a client SHALL keep at most one `attach` for a session in flight on a connection, and SHALL send `detach` for a session only when none of its views shows that session or waits for it. Binary output frames for a session that arrive after the client sent `attach` and before the matching `attached` event are that session's replay or a negotiated snapshot; the client SHALL display them, in order, before any output that follows. When a view is replaced by another view for the same session while its attach is in flight, the new view SHALL take over that attach and receive its buffered output and all later output. Snapshots during streaming and historical output SHALL NOT perform clipboard operations or produce replies to terminal report requests, the status probe `OSC 7501 ; ?` among them. Live output after `attached` SHALL retain its normal behavior even when buffered before a view is wired. The server SHALL filter clipboard operations and terminal report requests from replay before sending it over any transport. Clients SHALL retain their replay protection for older servers.

#### Scenario: Buffered output shown on attach
- **WHEN** a client attaches a view to a session whose buffered output ends with a shell prompt
- **THEN** the view shows that prompt before any output produced after the attach

#### Scenario: View replaced while its attach is in flight
- **WHEN** a view's attach is in flight and a new view for the same session replaces it
- **THEN** the client sends that session one `attach` and no `detach`
- **AND** the new view shows the buffered output and keeps receiving new output

#### Scenario: Last view closed
- **WHEN** the only view of a session is closed without closing the session
- **THEN** the client sends `detach` for that session

#### Scenario: Resume with old queries and copies
- **WHEN** historical output includes terminal color/status queries or OSC 52 clipboard operations, including across frame boundaries
- **THEN** restoring the view neither sends their replies into the session nor changes the clipboard
- **AND** live queries and clipboard writes after `attached` behave normally

#### Scenario: Status probe in a replay from an older server
- **WHEN** the replay of an older server, which forwards status probes, holds `ESC ] 7501 ; ? BEL`
- **THEN** `splitty attach` does not pass the probe on to a terminal that could answer it

### Requirement: PTY Size Events
The server SHALL send `size` with the `sessionId`, `cols`, `rows` and the `policy` in effect to every connection that streams a session whenever the session's PTY size set by the policy changes and whenever the policy is reconfigured. On `attach`, when the session has a known PTY size, including its initial size, the server SHALL send `size` before the snapshot or buffered output; a session whose size the policy no longer holds, because no connection showed or streamed it meanwhile, SHALL count with the size its PTY was last set to; after `create`, it SHALL send the session's size once one is set.

#### Scenario: Other clients learn the new size
- **WHEN** clients A and B stream a session and A's `resize` changes its PTY size to 100×30
- **THEN** B receives a `size` event with `cols` 100 and `rows` 30

#### Scenario: Size before the replay
- **WHEN** a client attaches to a session whose PTY size was set to 100×30 by the policy
- **THEN** it receives the `size` event before the first binary frame of the replay

#### Scenario: Size before the replay after every connection left
- **WHEN** the only connection that showed a session at 100×30 ends and a new connection attaches to it later
- **THEN** it receives a `size` event with 100×30 before the first binary frame of the replay

### Requirement: Attaching to an Existing Session
On a legacy or fallback `attach` with the `id` of an existing session, the server SHALL send that session's buffered output as binary output frames of at most 32 KiB each, preceded in those frames by the sequences that restore the terminal modes the buffered output starts in (see Terminal Modes in the Replay), then send an `attached` event with the `sessionId`, and then stream new output to the connection. Buffered output MUST be sent before any new output, and the buffered output and the live stream SHALL together contain every byte the session produced exactly once. For both snapshot and replay attachments, if the same connection already streams the session, the previous stream SHALL be replaced so that output is neither duplicated nor split between streams. Several connections MAY stream the same session at the same time, each receiving the complete output. Detaching, disconnecting or replacing a stream MUST NOT end or interrupt the session's output for later or other streams. `attach` MUST NOT change the PTY size; `cols` and `rows` in `attach` are ignored, and clients change the size with `resize`.

#### Scenario: Reattach replays buffered output
- **WHEN** a client attaches to a session that has 70 KiB of buffered output
- **THEN** it receives that output as three binary frames of at most 32 KiB each, in order
- **AND** then receives an `attached` event for the session

#### Scenario: Attach to an unknown session
- **WHEN** a client sends `attach` with an `id` that names no session
- **THEN** the server sends an `error` event with that `sessionId` and the message `session not found`

#### Scenario: Attach does not resize
- **WHEN** a client sends `attach` with `cols` 200 and `rows` 50
- **THEN** the session's PTY size is unchanged

#### Scenario: Reconnect keeps the session streaming
- **WHEN** a client streams a running session, disconnects, reconnects and attaches to the session again
- **THEN** it receives the replay followed by new output
- **AND** it receives no `closed` event while the process is running

#### Scenario: Two connections stream one session
- **WHEN** two connections attach to the same session and the process prints a line
- **THEN** both connections receive that line

#### Scenario: No gap between replay and live output
- **WHEN** a session produces output continuously while a client attaches
- **THEN** the bytes the client receives after the restored modes, buffered output followed by live output, contain no byte twice and miss none produced after the oldest replayed byte

#### Scenario: Replay after the buffer wrapped
- **WHEN** a program enabled bracketed paste and then printed more than the scrollback buffer holds, and a client attaches to its session
- **THEN** the replay begins with `CSI ? 2004 h`, ahead of the buffered output

### Requirement: Terminal Resize
On `resize` with a session `id`, `cols` and `rows`, the server SHALL record that size as the size at which the requesting connection shows the session, and SHALL set the session's PTY to the size its PTY size policy derives from the recorded sizes (see PTY Size Policy). The server SHALL answer every `resize` with a `size` event for the session to the requesting connection, carrying the session's PTY size after the report, also when the size did not change. When a `resize` carries `redraw: true` and the PTY size does not change, the server SHALL set the PTY one row short (one row more for a PTY of a single row) and SHALL set it back to its size 300 milliseconds later, so the session's processes redraw, without sending a `size` event for the intermediate size to legacy streams. An ordered stream SHALL receive both physical transitions so intervening output is parsed at its actual grid size. The two resizes are apart because a program that reads the size only when it handles the signal would otherwise find it unchanged and redraw nothing. A size change by the policy in between SHALL end the redraw with that size. A `resize` with `cols` or `rows` of 0 SHALL change nothing and be answered with an `error` event for the session.

#### Scenario: Resize applies to the PTY
- **WHEN** the only client showing a session sends `{"type":"resize","id":"<sid>","cols":100,"rows":30}`
- **THEN** the session's terminal reports 100 columns and 30 rows to its processes
- **AND** the client receives a `size` event with `sessionId` `<sid>`, `cols` 100 and `rows` 30

#### Scenario: Resize of an unknown session
- **WHEN** a client sends `resize` with an `id` that names no session
- **THEN** the server sends an `error` event with that `sessionId` and the message `session not found`

#### Scenario: Unchanged size is answered
- **WHEN** a client's `resize` does not change the session's PTY size because another active client shows it smaller
- **THEN** the PTY size stays the same
- **AND** the client receives a `size` event with the unchanged size

#### Scenario: Redraw without a size change
- **WHEN** a client sends `resize` with `redraw: true` and the PTY size stays 100 columns and 30 rows
- **THEN** the PTY is set to 100 columns and 29 rows, and 300 milliseconds later back to 100 columns and 30 rows
- **AND** legacy streams receive no `size` event with 29 rows and ordered streams see 29 rows followed by 30

### Requirement: Client Size Reports
With a server that announces `pty-size-v1`, a client SHALL report as `resize` the size of a shown pane (its panel visible on the active screen), report it again when the pane becomes shown, and send `hide` when it stops being shown. In a client with several windows (see `desktop-windows`) every window has its active screen: a pane is shown while its panel is visible on the screen a window shows, and SHALL stop being shown when its window becomes hidden while another window of the client stays visible, until that window is visible again. It SHALL report no other pane, except that it MAY report the other terminal tabs of a shown pane's tab group at that pane's measured size, follow that size, and send `hide` for them once the group stops being shown; the native app does. Its first report after an attach with a terminal snapshot SHALL omit the redraw request. Otherwise its first report after an attach SHALL carry `redraw: true` instead of resizing the PTY by one row and back. With other servers it SHALL resize the PTY as before, send none of these messages and resize no background tab.

#### Scenario: Background screen
- **WHEN** the user switches from a host's screen to another screen of the same host
- **THEN** the client sends `hide` for the sessions of the screen it left and `resize` for those of the screen it shows

#### Scenario: Background tab
- **WHEN** the native app shows a pane at 120×40 whose tab group holds a second terminal tab, and the window grows the pane to 140×45
- **THEN** it sends `resize` with 120×40 and then 140×45 for both sessions and no `hide` for the background tab
- **AND** when the user switches to that tab, it sends no `hide` for either session, and when another Screen is shown, it sends `hide` for both

#### Scenario: Older server
- **WHEN** a client attaches to a session of a server whose `mux.welcome` has no `pty-size-v1`
- **THEN** it resizes the PTY by one row and back after the attach and sends no `activity`, `idle` or `hide`

#### Scenario: Two windows on one server
- **WHEN** a client shows screen `s1` in one visible window and screen `s2` of the same server in another, and the first window switches to `s3`
- **THEN** it has reported the panes of `s1` and of `s2`, and the switch sends `hide` for the sessions of `s1` and none for those of `s2`

#### Scenario: Hidden window beside a visible one
- **WHEN** one of a client's two windows becomes hidden while the other stays visible
- **THEN** the client sends `hide` for the sessions of the screen the hidden window shows
- **AND** it sends `resize` for them when that window is visible again

#### Scenario: Screen moved to another window
- **WHEN** a screen moves to another window of its client, where its pane measures 100×30 instead of 120×40
- **THEN** the client sends `resize` with 100×30 for the pane's session and neither `detach` nor `attach`
