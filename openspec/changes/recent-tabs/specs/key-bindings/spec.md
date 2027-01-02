## ADDED Requirements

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
