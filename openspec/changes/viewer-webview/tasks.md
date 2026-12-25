# Tasks

## 1. Service

- [x] 1.1 `splitty-core`: `page` in the `text` source of a viewer record and the kind `page` of `open_viewer`, with the check of its address, kept in snapshots, and `viewer-pages-v1`. Unit in `mux/page.rs` and `mux/reducer.rs`: a page, every refused address, a page shown again, a record without `page` as before, the JSON of a page as an older version reads it.
- [x] 1.2 `splitty-server`: `splitty open <url>`. Unit in `cli/viewer.rs`: the address, the refusals, a server without pages.

## 2. Window

- [x] 2.1 `splitty-client-core`: the translation between the address of a pane and the one its page is loaded from, and a forward for a page. Unit: both directions, the unspecified and loopback addresses, a forward with another local port, IPv6, another port of `localhost`.
- [x] 2.2 `web_view.rs`: `Content::Page` beside `Content::Document`, and what an engine reports of a page: address, title, loading, ways back and forward, not reachable, an address for the system browser.
- [x] 2.3 `workspace/viewer/page.rs`: the pane with its bar, the question before a page of a host, the wait for a server, the forward, the keyboard. View tests with the engine that only notes what it is told: opened by the user and by a program, on this computer and on a host, a server that comes later, a new forward after a reconnect, an address entered, a window without an engine.
- [x] 2.4 "Open in Pane" for a link in a terminal, the addresses that a chat's message names, and a port of the host in view. Unit in `external_links.rs` for the addresses in a message; view tests beside those of the pane.

## 3. Engines

- [x] 3.1 Windows: an engine of its own for pages, a profile per host, the refusals. `tests/web_view.rs` with a small server of its own on `localhost`: a page with a WebSocket that reloads itself, a cookie that lasts and that another profile does not see, windows, downloads, permissions and other schemes refused, no bridge to the app, and documents still reach nothing.
- [x] 3.2 macOS: the same with a store per host, and `http` pages in the packaged app. Written and type-checked here; the engine test runs on macOS in CI only.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `docs/guide.md`, `docs/cli.md`, `docs/architecture.md`, `docs/protocol.ts`, the agent guide, `openspec/open-decisions.md` (PAGE-1 to PAGE-5), `roadmap/README.md`.
- [x] 4.2 Trial in the real window on Windows and Linux, recorded here: a development server with hot reload on this computer and on a host, a restart of it, a login, a second port, a page that an agent opens.
  - Windows with the service in WSL, a Vite project with React: "Open Link in Pane" on the address that the server prints showed the page about a second later as a tab named after it. A saved source file changed the page at once and kept its state. With the server stopped, loading again said that it does not answer, and the page came back by itself 1.3 s after the restart. Tabs, menus and settings lie above the page, the app's keys work out of it, and it keeps its state behind another tab.
  - The same on a host over SSH: the page was there after 1.4 s, through a forward that nobody had to open. Hot reload worked through it. While the connection was cut the page stayed, and it loaded itself anew after the return. `splitty open localhost:4000` on the host asked first, then waited for a server that was started later, and showed its page without another click.
  - Linux: the pane names the address and offers the browser.
  - A login that lasts, apart for each host, and a second port are part of the engine test, which ran on Windows.
  - Found on the way and corrected: a white flash before the first styles, `splitty open localhost:5173` without `http://`, the folder of a terminal that is opened from a page, and the port list and the menu beside the plus, which did nothing while a page was in front.

## 5. Completion

- [ ] 5.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
- [ ] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
