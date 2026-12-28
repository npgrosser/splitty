## Why

Agents name the files that they have written or looked at. To see one, its path has to be copied from the chat and passed to `splitty open` in another tab.

## What Changes

- The name of a file in code font in an answer is a link, and links to files in a message work: a click shows the file in a pane, as `splitty open` does from the terminal of the agent.
- Names without a leading `/` count from the folder in which the agent works, and `~/` from the home of its user. A place in the file, such as `:12`, is left out.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `agent-session-view`: links in messages.

## Impact

`splitty-client-core` (which words name a file, the command that opens it), `splitty-gpui` (chat). `open_viewer` takes the file as it does from the CLI: no change of the protocol, of stored data or of the server.

## Architecture impact

One relationship: `external_links` asks the mux module of `splitty-core` which files a viewer pane may name. The modules are inside existing components, and the Markdown parser that the toolkit has already is a dependency of `splitty-gpui`.

## Decisions

- OFC-1 (provisional, tbd): a word in code font counts as a file by its extension, or as one of a few names such as `Makefile`. Whether it exists is seen in the pane, which says so. The alternative is to ask the host first, which needs a new message and a newer host.
- OFC-2 (provisional, tbd): only names in code font are links, and only in answers. Plain words are left alone, since a path there has no clear end.
- OFC-3 (provisional, tbd): the file opens at its beginning, also when the link names a line.
