## ADDED Requirements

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
