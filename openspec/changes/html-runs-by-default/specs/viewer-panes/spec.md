# viewer-panes Specification Delta

## MODIFIED Requirements

### Requirement: Keeping A Shown Document Current
While a viewer pane of a `file` document is shown in a visible window, the client SHALL read its document again with `ifVersion` at most every 2 seconds, or half a second after the arrival of a new version of a running document (see Running A Document), and at once when a snapshot carries a higher `revision` for it, and SHALL show a changed content in place of the old one, keeping the reading position as far as the new content allows. A pane that is not shown, and every pane of a hidden window, SHALL send no reads. When a read fails, the pane SHALL say why in place of the content and offer to read again, and SHALL keep reading, so that a document that can be read again shows by itself.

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
A client SHALL render a document named `.md`, `.markdown`, `.mdown`, `.html` or `.htm` of at most 2 MiB and offer to switch to its source; show PNG, JPEG, GIF, WebP and SVG images as images; show other documents whose first 8 KiB hold no NUL byte as text with line numbers and syntax highlighting chosen by the file's name; show any other document as a notice with its size and without its content; show a `text` document with the `format` `markdown` as a rendered Markdown document; and show any other `text` document as plain text. Rendering follows "Rendered Documents Are Inert" of `access-control`. Where the system has a web engine, an HTML file runs with its scripts instead ("Running A Document").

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

### Requirement: Running A Document
Where the system has a web engine that the client can hold to "Running Documents Are Isolated" of `access-control`, a file named `.html` or `.htm` SHALL run in its pane with its scripts, also one that is too large to be rendered and one of a host. Elsewhere the client SHALL offer nothing of this.

With the setting `viewer.runHtml` (see `settings`), a document SHALL run by itself when its pane is first in sight: shown in a visible window, not behind another tab and not on another screen. It SHALL start in the rendered view instead while a process waits for its review (see `viewer-annotations`, Waiting For A Review) or while it has open annotations. The rendered view, or the source of a file that is too large for it, SHALL stay in place until the engine has something to show, and SHALL stay for good when the engine cannot start a document that nobody has asked for. Without the setting a document SHALL start in the rendered view. In each of these cases the pane SHALL offer to run it. Turning the setting off SHALL end the documents that run by themselves.

A document that starts by itself SHALL NOT take the keyboard from where the user has it. It gets it only as what its pane shows, if that pane has it.

At most 8 documents SHALL run by themselves in a window at once. One more in sight SHALL end the one that has been out of sight for longest, and SHALL stay in the rendered view while all of them are in sight. One that has been ended so SHALL run again from its beginning when it is next in sight. A document that the user has run is not ended for another one.

Opening the comments of a running document SHALL show its rendered view, where passages can be marked, and so SHALL a process that begins to wait for its review. The document SHALL keep its state behind it, and the pane SHALL offer the way back. Closing the comments SHALL lead back as well, if opening them has led away and no process has begun to wait for a review since.

Only what the pane has read from the file that it names SHALL run in it. The user's choice between the running document and the rendered view SHALL count for one document in one pane of one window. It SHALL NOT be stored or sent to the service. A document SHALL be loaded at the size that its pane has, so that one that measures itself while it loads fits.

A new version of the document SHALL run in place of the old one, at the same reading position while the document still has it. The client SHALL hand it over only once a read that began half a second or more after its arrival has found the file unchanged. Where the old version ended with `</html>` and the new one does not, that read SHALL have begun 5 seconds after the arrival. A file that does not come to rest SHALL be shown all the same: the first version that arrives 5 seconds after the first one of those that were held back is handed over, unless it lacks that end. A read that a write has interrupted SHALL leave the running document in place, and so SHALL content that is no text until it has come to rest in the same way; then the document SHALL end, and the next one that can be shown SHALL start by itself as the first one does. A document that has ended by itself SHALL take each version at once. While the document cannot be read for another reason, the pane SHALL say so as for any other, and the next version that can be read SHALL run there again without being asked. When a document ends by itself, its pane SHALL say so and offer to run it again.

#### Scenario: A report of an agent
- **WHEN** an agent runs `splitty open report.html` and the pane comes to the front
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
