# Proposal

## Why

A trusted HTML file gets its local images, scripts, styles and fonts as `data:` URLs that the client writes into a copy of the document. This breaks ordinary reports in two ways:

- A document with a content security policy of its own, such as `img-src 'self' file:`, blocks every embedded resource, although the same file works in a browser. Nothing in the pane says so.
- All resources together may have 4 MiB. A report with a dozen screenshots loses most of them. The pane only counts them.

Embedding also enlarges each resource by a third, repeats it at each use and leaves references with HTML entities unresolved (backlog, "HTML resource spelling and repeats").

## What Changes

- The running document keeps its text. The engine gets the permitted files from memory, under the document's own private address, at the place they have below the granted folder. `'self'` in the document's policy covers them.
- The window reads each file by itself, in chunks, with the file's own version. A page may have up to 128 files, 8 MiB each and 32 MiB together. A new version of the document reads again only the files that have changed.
- The pane says which files are missing and why.
- A host without the new capability keeps serving the earlier supplement with its limits. An earlier window keeps working with a new host.

Out of scope: network access, files that scripts ask for by a computed name, nested stylesheet imports, SVG and media files as resources, grants that outlast the window, running documents on Linux.

## Capabilities

### Modified Capabilities

- `access-control`: where a running document's resources come from, and the limits of reading them.
- `viewer-panes`: the read of a single resource, and what the pane says about missing ones.

## Impact

`viewer.read.htmlAssets` gets an optional `file`, offered as `viewer-html-assets-v2`. The service, the client and the desktop app change. No stored data, setting or layout changes. It implements no roadmap milestone.
