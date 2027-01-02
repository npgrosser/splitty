# key-bindings Specification

## Purpose
TBD - created by archiving change native-key-bindings. Update Purpose after archive.

## Requirements

### Requirement: Window Commands
The native window SHALL name every action a key can start as a command with a stable identifier (lowercase words joined by `.` and `-`, such as `screen.next`, `tab.move-left`, `screen.select.3`). Every command other than the palette's own SHALL be reachable from the command palette whether or not a key is bound to it. The palette SHALL leave out a command that the system or the device cannot carry out. Wherever the window shows the key of a command (the palette, menus, tooltips, hints, the Keyboard page), it SHALL show the key currently bound, and none for an unbound command. The `--help` text SHALL list the default keys.

#### Scenario: Rebound key in a menu
- **WHEN** the user binds `pane.split-right` to another key
- **THEN** the terminal's context menu and the palette show the new key beside Split Right

#### Scenario: Unbound command
- **WHEN** a command has no key
- **THEN** the palette lists it without a key and running it there carries it out

#### Scenario: Command without a use here
- **WHEN** the application runs on a system on which it cannot take a screenshot
- **THEN** the palette lists no command for screenshots

### Requirement: Default Keys
The window SHALL bind default keys per platform. Defaults SHALL NOT take a character, editing or navigation key without a modifier, nor Ctrl with a letter alone, from the programs in a terminal; the one function key they take is F11 for full screen on Linux and Windows. History scrolling with Shift and PageUp, PageDown, Home or End SHALL apply only while the terminal shows its normal screen. A key press bound to a command SHALL NOT reach the terminal; a key press bound to none SHALL. The next and previous Screen SHALL follow the order of the Drawer and wrap around.

#### Scenario: Keys left to terminal programs
- **WHEN** a terminal has the focus and the user presses Ctrl+B or Ctrl+F with the default bindings
- **THEN** the program in the terminal receives the key

#### Scenario: Next Screen
- **WHEN** the last Screen of the Drawer is shown and the user presses the key of `screen.next`
- **THEN** the first Screen of the Drawer is shown and the terminal receives no input

#### Scenario: History keys on the alternate screen
- **WHEN** a program shows the alternate screen and the user presses Shift+PageUp
- **THEN** the program receives the key

### Requirement: Bindings File
The user's bindings SHALL be read from `keybindings.json` in the configuration directory of the computer the application runs on: an object whose `bindings` maps command identifiers to lists of chords. A chord SHALL be modifier names (`ctrl`, `alt`, `shift`, and `cmd` on macOS or `super` elsewhere) and one key name joined by `+`. A listed command SHALL have exactly the listed chords in place of its defaults, and none for an empty list; a chord listed for a command SHALL no longer start the command that has it by default. An unknown identifier, a chord that cannot be read, and a chord that is plain typing (a character, Enter, Tab, Escape, Backspace or a navigation key without a modifier other than Shift; Shift with PageUp, PageDown, Home or End is not) SHALL be reported and skipped while the rest applies; a command whose list holds no usable chord SHALL keep its default keys. A missing or unreadable file SHALL leave the defaults. The file SHALL NOT be read or written by the starts that leave the remembered appearance alone.

An optional top-level `macosOptionAsAlt` in the same file SHALL accept `auto`, `never` or `always`. A missing value SHALL mean `auto`. An invalid value SHALL be reported and fall back to `auto` without discarding bindings. Editing or resetting shortcuts SHALL preserve this preference.

#### Scenario: Invalid Option preference
- **WHEN** the file specifies an unknown Option mode and a valid shortcut
- **THEN** the shortcut works and the window reports the problem and uses automatic mode

#### Scenario: Replaced and removed keys
- **WHEN** the file binds `screen.next` to `alt+n` and `drawer.toggle` to an empty list
- **THEN** Alt+N shows the next Screen, Ctrl+Tab reaches the terminal, and the drawer has no key

#### Scenario: Chord taken from another command
- **WHEN** the file binds `tab.new` to the default chord of `pane.maximize`
- **THEN** the chord opens a new tab and `pane.maximize` has no key

#### Scenario: Problems in the file
- **WHEN** the file names an unknown command, a chord that cannot be read and binds a command to `a`
- **THEN** these three are reported, the other entries apply, typing `a` reaches the terminal, and the command bound to `a` keeps its default keys

### Requirement: Keyboard Settings
The settings SHALL list every command with its current keys, grouped and searchable, and SHALL let the user record a new chord for a command, remove its key and return it to the default. A change SHALL apply at once and be written to the bindings file. Recording a chord another command holds SHALL say which command loses it; recording a chord that terminal programs commonly use (Ctrl with a letter, Alt with a letter on Linux and Windows) SHALL be allowed with a note. While a chord is being recorded, the pressed keys SHALL NOT start commands or reach a terminal.

On macOS the keyboard settings SHALL let the user choose how both Option keys work for unbound printable input in terminals. Automatic mode SHALL use Alt with U.S. Standard and U.S. International and native text input on other or unknown layouts. Always SHALL use Alt on every layout and Never SHALL use native text. Commands retain priority. Non-printable keys and combinations with Control, Command or Fn remain outside this choice.

#### Scenario: Change layouts
- **WHEN** automatic mode is active and the layout changes from U.S. Standard to German
- **THEN** Option+B acts as Alt+B before the change and Option+7 types a pipe after it
- **AND** Option+N followed by Space delivers one tilde and nothing before the commit

#### Scenario: Override the layout
- **WHEN** the user chooses Always on German, then Never
- **THEN** an unbound Option+7 first sends Alt+7 and then types a pipe, with the last choice retained after restart
- **AND** a shortcut assigned to Option+7 takes precedence in either mode

#### Scenario: Record a key
- **WHEN** the user records Ctrl+Shift+N for `screen.new`
- **THEN** the chord creates a Screen at once, the page shows it, and the bindings file holds it

#### Scenario: Reset
- **WHEN** the user resets a command whose key was changed
- **THEN** the command has its default keys and the file no longer lists it

### Requirement: Arrange Mode
The command `pane.arrange` SHALL start a mode on the focused pane in which the arrow keys move the nearest split edge in the arrow's direction, Shift with an arrow moves the pane into the neighboring group in that direction, and Escape or Enter ends the mode. While the mode is on, the window SHALL say so, and keys SHALL NOT reach the terminal. Leaving the Screen or losing the pane SHALL end the mode.

#### Scenario: Resize from the keyboard
- **WHEN** arrange mode is on in the left pane of two side by side and the user presses the right arrow
- **THEN** the left pane grows and the right pane shrinks by one step

#### Scenario: Move into the neighboring group
- **WHEN** arrange mode is on and the user presses Shift with the right arrow
- **THEN** the pane becomes a tab of the group on its right

#### Scenario: End of the mode
- **WHEN** the user presses Escape in arrange mode
- **THEN** the next key press reaches the terminal again

### Requirement: Agent commands

On platforms with agent views, the window SHALL offer configurable commands to toggle between the focused pane's terminal and chat and to open its Agents overview. Switching SHALL focus the destination when ready and preserve an unsent draft for the same linked session. The overview SHALL be reachable with a collapsed drawer without changing its pinned state.

#### Scenario: Return to an unfinished prompt
- **WHEN** a user toggles to the terminal and back in the same linked session
- **THEN** the draft is still present, ready for input, and neither command has sent a message or typed into the terminal

### Requirement: Find in the focused pane
The desktop SHALL route Find to the focused terminal, chat or searchable document. With default keys Ctrl+F on Linux and Windows SHALL find in a chat or searchable document and SHALL remain program input in a terminal. Cmd+F on macOS SHALL find in the focused pane. Find SHALL keep queries local. Chat search SHALL include visible text in an unfinished reply.

#### Scenario: Focus moves
- **WHEN** focus moves from a chat to its terminal on Linux and Ctrl+F is pressed with default keys
- **THEN** only the program receives that key

#### Scenario: A streaming answer
- **WHEN** a searched word occurs in the current answer before it is recorded
- **THEN** the chat finds it without waiting for the answer to finish

#### Scenario: Document search
- **WHEN** the user searches a text document and steps past the last match
- **THEN** the first match becomes current and the search sends no input to another pane

### Requirement: Group Sizes By Command
The commands `pane.widen`, `pane.narrow`, `pane.heighten` and `pane.shorten` SHALL change the room of the focused group by a tenth of the nearest split around it in that direction. All others in that split SHALL give or take their part, and none SHALL become smaller than a twentieth of it. `pane.equalize` SHALL give the same size to all parts of each split of the shown Screen. A command that is given before the last one has taken effect SHALL build on that one, and one that is given after somebody else has changed the sizes SHALL build on theirs.

#### Scenario: Wider at the cost of all others
- **WHEN** three groups beside each other have 40, 30 and 30 percent of the width and the user runs *Make Group Wider* in the first
- **THEN** they have 50, 25 and 25 percent

#### Scenario: Twice in a row
- **WHEN** the user runs *Make Group Wider* twice before the server has confirmed the first
- **THEN** the group has grown by two steps

#### Scenario: Changed elsewhere
- **WHEN** a group has grown from 50 to 60 percent, another client gives it 50 percent again, and the user runs *Make Group Wider*
- **THEN** it has 60 percent

#### Scenario: Nothing beside it
- **WHEN** the shown Screen holds one group and the user runs *Make Group Wider*
- **THEN** nothing changes and no operation is sent

### Requirement: Keys Of The Recent Lists
Where a document or the file explorer has the keyboard, Ctrl+E SHALL open the recent files, on macOS as well, unless a command is bound to it. It SHALL stay with a program in a terminal, a chat, a text field, a file that is being edited and a running document. While a list of recent tabs or files is open, the key that opens it SHALL go one further down in it, the key of the other list SHALL show that one, and the Tab key SHALL lead from one to the other.

#### Scenario: A program uses the key
- **WHEN** a terminal has the focus and the user presses Ctrl+E with the default bindings
- **THEN** the program in the terminal receives the key

#### Scenario: The file explorer
- **WHEN** the file explorer has the keyboard and the user presses Ctrl+E
- **THEN** the recent files open and no terminal receives input

#### Scenario: A text field of the explorer
- **WHEN** the field that filters a folder has the keyboard and the user presses Ctrl+E
- **THEN** the list does not open

#### Scenario: The same key again
- **WHEN** the recent tabs are open and the user presses the key of `tab.recent` twice
- **THEN** the chosen row is two further down, and after the last one it is the first
