# Spec Delta

## MODIFIED Requirements

### Requirement: Links in messages

A deliberate click on a link in a message SHALL open HTTP and HTTPS addresses under the rules for links of the same terminal, including addresses that mean the machine of a remote terminal. The name of a file that an answer of the agent sets in code font SHALL be a link to it once the answer is complete, and SHALL mean the characters that the user sees. The text of the answer SHALL stay as the agent wrote it. A deliberate click on a link to a file SHALL show that file of the agent's machine in a viewer pane, placed as a document that a program shows from the terminal of the agent (see `viewer-panes`, Opening A Viewer). A relative name SHALL count from the folder of the agent's session, or from that of its terminal where the session tells none, and a leading `~/` from the home of the user whose folder that is. The file SHALL be shown at the lines that its name or the link names, such as `:12` or `#L12-L20`, and at the heading that a link names after `#` (see `viewer-panes`, Opening A File At A Place). No file SHALL be read before the click. Any other target SHALL NOT be opened, and the user SHALL learn what happened instead.

#### Scenario: A link names a local file
- **WHEN** an agent that works in `/home/me/app` on a remote host writes `docs/plan.md:12` in code font, and the user clicks it
- **THEN** a viewer pane in front of the agent's terminal shows line 12 of `/home/me/app/docs/plan.md` of that host

#### Scenario: A command in code font
- **WHEN** an answer has `cat docs/plan.md`, `self.drag` or `/release` in code font
- **THEN** none of them is a link

#### Scenario: A link that is neither a page nor a file
- **WHEN** a user clicks a link whose target is no web address and stands for no file
- **THEN** nothing is opened and the target is copied with a notice

#### Scenario: A name that looks like an address
- **WHEN** an answer has `/w/%2e%2e/notes.md` in code font, and the user clicks it
- **THEN** the pane is for the file of exactly that name, not for `/notes.md`

#### Scenario: Another session names a file
- **WHEN** a message of another session in the conversation has the name of a file in code font
- **THEN** it is no link
