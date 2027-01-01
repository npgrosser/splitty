# Design

## Context

`trust-html-documents` lets the owning service verify a trusted document and return its static local resources in one JSON map of Base64. The client writes them as `data:` URLs into the engine's copy of the document. The engines already answer every request of a document from memory, and the built-in player already gets its recording from its private origin that way.

One connection may hold 32 MiB of unfinished data and a viewer document 8 MiB, so a larger map in one answer is not possible.

## Goals / Non-Goals

Show a report as a browser shows the same file, within the same isolation. Name what is missing. Keep old and new hosts and windows compatible.

No general file access for the engine: it can only name what the window has read for this document under its grant.

## Decisions

### The engine gets files, not a rewritten document (SHR-1)

The engine is handed the document's unchanged text, its path below the granted folder and the files read for it, by their paths below that folder. It loads the document from `<private origin>/<path>` and resolves relative references itself. A request for the path of a file that was read gets its bytes and its checked type; one that names a resource type and was not read gets 404; any other path of the origin is the document, as before, since a script may move the document to another address of its own.

The response policy of a document adds `'self'` for images, scripts, styles and fonts. This origin has no server: all its requests end in the app. `connect-src`, `worker-src`, `media-src` and `frame-src` stay as they are, so scripts cannot read files as data. Every response carries `nosniff` and the same policy.

The path below the granted folder becomes visible to the document's scripts. They are trusted, have no network, and would see the whole path in a browser. Alternatives: adding `data:` to the document's own policy, which changes what its author wrote and keeps the size and entity problems; flat invented names, which need the rewriting again and break references from stylesheets.

### One read per file (SHR-2)

With `viewer-html-assets-v2` `htmlAssets` takes `file: {source, maxBytes}` instead of `sources`. The answer is the file itself in ordinary chunks with its ordinary file version, and `ifVersion` works. Each chunk checks the document's version, resolves the reference within the grant without following links, and checks size and type again: the service keeps nothing between chunks.

The window first verifies the document with an empty `sources` as before, then reads one file after the other, and adds what a stylesheet names. It counts the total itself and passes what is left as `maxBytes`. The document starts when all files are there or refused. Refusals belong to one file; only a failed verification of the document fails the grant. `changed` starts over with a new read of the document. `busy` and a request that could not be sent are tried again, three times at most.

For a new version of the same document under the same grant the window keeps the files it has and asks for each with `ifVersion`. Revoking, another file, and a new connection drop them, and end a transfer before its next chunk.

Alternatives: one larger map, which the connection's budget forbids; a list with sizes first, which adds a format and a round trip and saves nothing.

### Limits (SHR-3)

128 files, 8 MiB per file (the limit of any viewer document), 32 MiB per document. Eight documents run by themselves at once, so 256 MiB are held for these. While one version follows another, up to two further sets of this size can exist for that document: what it had, as far as 32 MiB reach, and what arrives. Files are shared between versions and with the rendered view instead of being copied. Documents that neither run nor are in sight give theirs up once they hold more than 32 MiB together. A transfer counts against the connection until the window has taken the file over.

### Older hosts

A host that offers only `viewer-html-assets-v1` is asked as before, with 32 references, 2 MiB each and 4 MiB together. The window puts the map's entries under their paths, so the engine side is the same. The service still answers the earlier request for earlier windows.

## Risks / Trade-offs

- A script source at the private origin is new to the policy. Inline scripts were already allowed there, so it gives no new authority, and the origin answers only from the window's memory.
- Many small files on a slow connection take one round trip each. The rendered view stays in place meanwhile.
- A script that moves its document to another folder of its address by the history interface changes where later relative references start, as in a browser. After a new version such a document misses its files until it is opened again (backlog).
- WebKit has to take `'self'` for the document's scheme. The player relies on it already. The engine test covers it in CI on macOS.

Tests use the test engine for the window's side, the service's own dispatcher for reading, and the real engines for the private origin and a document with a policy of its own.

## Provisional decisions

- SHR-1 (2027-01-01, provisional, tbd): serve files from the document's private origin under their paths below the granted folder.
- SHR-2 (2027-01-01, provisional, tbd): one versioned read per file, by a second capability.
- SHR-3 (2027-01-01, provisional, tbd): 128 files, 8 MiB per file, 32 MiB per document. Replaces the limits of HI-2 where the host supports it.

## Architecture impact

Descriptions of `server.client_session`, `gpui_web_view` and `gpui_workspace` in `architecture/*.c4`, and the HTML trust part of Viewer Panes in `docs/architecture.md`. New relationship `gpui_web_view -> client_core.client_document`, which tells the kind of a file and the path that an address names. No new component.
