# viewer-panes Delta

## ADDED Requirements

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
