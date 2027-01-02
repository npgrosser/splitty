# Spec Delta

## MODIFIED Requirements

### Requirement: Rendered Documents Are Inert
A client SHALL render a Markdown or HTML document without executing any script, event handler attribute or `javascript:` URL in it, without frames, objects, embedded documents or forms, and without loading anything over the network or from Splitty's own service: images SHALL show only from `data:` URLs or in-memory bytes of a permitted HTML resource supplement. Only a trusted HTML file that runs (see `viewer-panes`, Running A Document) is exempt, while it runs, and "Running Documents Are Isolated" applies to it instead. The rendered document SHALL stay inside its pane: its styles SHALL apply only within the rendered document, and nothing it positions SHALL cover anything outside the pane. Only a key or a whole click of the user on a link SHALL follow it: a press and a release at the same place of the same rendered text. A link SHALL open an `http:` or `https:` URL through the external opener, where `localhost` is the machine of the pane as for a link in a terminal; a relative link, an absolute path and a `file:` URL without a host the named file or folder of that machine in a viewer pane, as a document opened from this one (see `viewer-panes`, Opening A Viewer) and at the lines or the heading that the link names (see `viewer-panes`, Opening A File At A Place); and a link to such a place of the document itself SHALL lead there. An empty fragment and `top` SHALL lead to the beginning. In a rendered HTML document, which does not know the places of its parts, every other link to an anchor SHALL do nothing, and so SHALL any other link.

#### Scenario: A script in an HTML report
- **WHEN** a viewer pane renders an HTML file holding `<script>`, an `onerror` attribute and a `javascript:` link
- **THEN** no script runs and the link does nothing when clicked

#### Scenario: An image from the server's origin
- **WHEN** a Markdown document holds `![x](/api/mux/state)` or `![x](http://127.0.0.1:9800/api/mux/state)`
- **THEN** the window sends no request for it and shows the image's alt text

#### Scenario: A load hidden in a style
- **WHEN** an HTML document's style sheet or `style` attribute holds `background: var(--x, url(/api/mux/state))` or a `url()` spelled with CSS escapes inside `var()`
- **THEN** the window sends no request for it

#### Scenario: An overlay
- **WHEN** an HTML document holds an element with `position: fixed` covering the whole viewport
- **THEN** that element stays inside the viewer pane, and the rest of the window remains usable

#### Scenario: A link to a website
- **WHEN** the user clicks an `https:` link in a rendered document
- **THEN** the system browser opens it, and the window does not navigate

#### Scenario: A link to a file
- **WHEN** the document `/srv/docs/plan.md` of a host holds `[notes](../notes.md)` and the user clicks it
- **THEN** a viewer pane next to it shows `/srv/notes.md` of that host, and the document is shown again when that pane is closed

#### Scenario: Half a click
- **WHEN** the user presses the button beside a link and releases it on the link, or the document is rendered anew between press and release, or the press selects text
- **THEN** nothing opens

#### Scenario: A document that has gone
- **WHEN** the user clicks a link to `http://localhost:3000/` in a document of a host, and its pane is closed before the forward of port 3000 is ready
- **THEN** no browser opens

#### Scenario: A link to a heading
- **WHEN** a Markdown document holds `[goal](#the-goal)` and the heading `## The goal` outside the part in view, and the user clicks the link
- **THEN** the document shows that heading, and no pane opens

#### Scenario: A link to a heading of another file
- **WHEN** the document `/srv/docs/plan.md` holds `[goal](goals.md#the-goal)` and the user clicks it
- **THEN** a viewer pane next to it shows the heading `## The goal` of `/srv/docs/goals.md`

#### Scenario: A link of another kind
- **WHEN** the user clicks a link to `javascript:alert(1)`, `mailto:me@example.com`, `tel:12345` or `//example.com/a`
- **THEN** nothing opens
