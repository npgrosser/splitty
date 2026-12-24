## MODIFIED Requirements

### Requirement: Keeping A Shown Document Current
While a viewer pane of a `file` document is shown in a visible window, the client SHALL read its document again with `ifVersion` at most every 2 seconds, and at once when a snapshot carries a higher `revision` for it, and SHALL show a changed content in place of the old one, keeping the reading position as far as the new content allows. A pane that is not shown, and every pane of a hidden window, SHALL send no reads. When a read fails, the pane SHALL say why in place of the content and offer to read again, and SHALL keep reading, so that a document that can be read again shows by itself.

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
A client SHALL render a document named `.md`, `.markdown`, `.mdown`, `.html` or `.htm` of at most 2 MiB and offer to switch to its source; show PNG, JPEG, GIF, WebP and SVG images as images; show other documents whose first 8 KiB hold no NUL byte as text with line numbers and syntax highlighting chosen by the file's name; show any other document as a notice with its size and without its content; show a `text` document with the `format` `markdown` as a rendered Markdown document; and show any other `text` document as plain text. Rendering follows "Rendered Documents Are Inert" of `access-control`. The user can have the scripts of an HTML file run instead ("Running A Document").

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

## ADDED Requirements

### Requirement: Running A Document
Where the system has a web engine that the client can hold to "Running Documents Are Isolated" of `access-control`, the client SHALL offer to run the scripts of a file named `.html` or `.htm`, also of one that is too large to be rendered. Elsewhere it SHALL offer nothing.

Running SHALL be a choice for one document in one pane of one window. It SHALL NOT be stored or sent to the service. Another document in the pane, the pane in another window and a new start of the client SHALL begin with the inert rendering. A document SHALL be loaded at the size that its pane has, so that one that measures itself while it loads fits. A new version of the document SHALL run in place of the old one, at the same reading position while the document still has it. While the document cannot be read, the pane SHALL say so as for any other, and the next version that can be read SHALL run there again without being asked. When a document ends by itself, its pane SHALL say so and offer to run it again.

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
- **THEN** the running document ends and the other file is rendered inert

#### Scenario: A report with a large library
- **WHEN** a viewer pane shows an HTML file of 5 MiB
- **THEN** the pane shows its source and offers to run it

#### Scenario: A document that ends
- **WHEN** the process of a running document ends unexpectedly
- **THEN** the pane says so and offers to run the document again, and the rest of the window is not affected
