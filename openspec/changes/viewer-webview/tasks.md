# Tasks

## 1. Service

- [x] 1.1 `splitty-core`: `page` in the `text` source of a viewer record and the kind `page` of `open_viewer`, with the check of its address, kept in snapshots, and `viewer-pages-v1`. Unit in `mux/page.rs` and `mux/reducer.rs`: a page, every refused address, a page shown again, a record without `page` as before, the JSON of a page as an older version reads it.
- [x] 1.2 `splitty-server`: `splitty open <url>`. Unit in `cli/viewer.rs`: the address, the refusals, a server without pages.
- [x] 1.3 The host and port of an address are checked as a client reads them, and the address stays out of the control API's answers. Unit in `mux/page.rs`; in-process: extend `the_control_api_leaves_out_the_text_a_viewer_shows`.
- [x] 1.4 The local service names each of its forwards (`ForwardInfo::id`, `docs/protocol.ts`). In-process: extend `ipv6_occupation_blocks_saved_open_and_supervisor_rebuild_without_moving` in `hub/forwards.rs`: the same name while it is built anew, another one for the next forward of the same ports.

## 2. Window

- [x] 2.1 `splitty-client-core`: the translation between the address of a pane and the one its page is loaded from, and a forward for a page. Unit: both directions, the unspecified and loopback addresses, a forward with another local port, IPv6, another port of `localhost`.
- [x] 2.2 `web_view.rs`: `Content::Page` beside `Content::Document`, and what an engine reports of a page: address, title, loading, ways back and forward, not reachable, an address for the system browser.
- [x] 2.3 `workspace/viewer/page.rs`: the pane with its bar, the question before a page of a host, the wait for a server, the forward, the keyboard. View tests with the engine that only notes what it is told: opened by the user and by a program, on this computer and on a host, a server that comes later, a new forward after a reconnect, an address entered, a window without an engine.
- [x] 2.4 "Open in Pane" for a link in a terminal, the addresses that a chat's message names, and a port of the host in view. Unit in `external_links.rs` for the addresses in a message; view tests beside those of the pane.
- [x] 2.5 A page lives as long as the forwards that it may have come through, also out of view, and the user's word for a port as long as its forward (`Ways`, `Opened`, `ForwardSnapshot::keeps`). It counts at the click and for one forward, and only a click opens one (`ForwardResult::forward`). View: `a_page_lives_as_long_as_its_forward`, `a_page_ends_with_the_forward_that_it_is_about_to_come_through`, `a_page_that_has_left_a_forward_starts_anew_when_it_ends`, `a_page_whose_address_nobody_can_read_ends_with_its_forward`, `a_program_has_to_ask_again_once_the_forward_of_its_port_has_ended`, `a_forward_without_a_name_is_known_by_its_ports`.
- [x] 2.6 A page that goes to another port of its host by itself asks first, and elsewhere it goes as in a browser. View: `a_page_that_goes_to_another_port_by_itself_waits_for_the_user`, `a_page_of_a_host_leads_elsewhere_and_back`.
- [x] 2.7 A page outlasts the connection to its host, another pane under its name starts anew, and an address that cannot be read is named. View: `a_page_outlasts_the_connection_to_its_host_but_not_its_pane`, `a_page_ends_with_its_screen_while_others_are_still_to_come`, `a_record_without_an_address_shows_what_it_names`.
- [x] 2.8 "Try again" asks once, a server that has been asked is left alone, an address can follow a page that has failed, and a covered page has no keyboard. View: `a_page_asks_a_server_that_does_not_answer_again`, `another_page_follows_one_that_has_failed`, `a_page_has_the_keyboard_only_in_the_focused_pane`.
- [x] 2.9 The window's common sign (`workspace/working.rs`) while a page connects and until it or a running document has something to show, and a small one in the bar while a page after the first one loads. View: a case in `a_page_of_a_host_waits_for_the_user_and_then_for_its_forward`, `the_first_page_appears_once_it_has_loaded`, `a_first_page_that_loads_for_long_appears_before`.

## 3. Engines

- [x] 3.1 Windows: an engine of its own for pages, a profile per host, the refusals. `tests/web_view.rs` with a small server of its own on `localhost`: a page with a WebSocket that reloads itself, a cookie that lasts and that another profile does not see, windows, downloads, permissions and other schemes refused, no bridge to the app, and documents still reach nothing.
- [x] 3.2 macOS: the same with a store per host, and `http` pages in the packaged app. Written and type-checked here; the engine test runs on macOS in CI only.
- [x] 3.3 Windows: a refused address gets no request. Engine test: a redirect and a script lead to a server that notes who asks. A page that was refused an address no longer says that it loads. It also names what the page was refused and why.

## 4. Documents

- [x] 4.1 `docs/files-and-editors.md`, `docs/guide.md`, `docs/cli.md`, `docs/architecture.md`, `docs/protocol.ts`, the agent guide, `openspec/open-decisions.md` (PAGE-1 to PAGE-5), `roadmap/README.md`.
- [x] 4.2 Trial in the real window on Windows and Linux, recorded here: a development server with hot reload on this computer and on a host, a restart of it, a login, a second port, a page that an agent opens.
  - Windows with the service in WSL, a Vite project with React: "Open Link in Pane" on the address that the server prints showed the page about a second later as a tab named after it. A saved source file changed the page at once and kept its state. With the server stopped, loading again said that it does not answer, and the page came back by itself 1.3 s after the restart. Tabs, menus and settings lie above the page, the app's keys work out of it, and it keeps its state behind another tab.
  - The same on a host over SSH: the page was there after 1.4 s, through a forward that nobody had to open. Hot reload worked through it. While the connection was cut the page stayed, and it loaded itself anew after the return. `splitty open localhost:4000` on the host asked first, then waited for a server that was started later, and showed its page without another click.
  - After the review, again on Windows with a host over SSH: a page kept its state while the connection was cut and after its return. When its forward was stopped in the port list, the pane said so, and the server heard nothing more. A click on a link to another port went there, also where this computer used that port itself. A link that redirected to a third port asked first, its server got no request, and Back led to the page as it had been. Another site opened in the pane without a question, and Back led from it to the page of the host.
  - Linux: the pane names the address and offers the browser.
  - A login that lasts, apart for each host, and a second port are part of the engine test, which ran on Windows.
  - Found on the way and corrected: a white flash before the first styles, `splitty open localhost:5173` without `http://`, the folder of a terminal that is opened from a page, and the port list and the menu beside the plus, which did nothing while a page was in front. Later a page on a host that lost its state with each break of the connection (2.7), and one that said for ever that it loads once it had been refused an address (3.3).

## 5. Completion

- [x] 5.1 Independent review by a non-builder from a different model family, with the lead's decisions and one recheck of confirmed blockers.
  - Review (2026-12-25): GPT-6.3 Astra, effort high, of another model family than the builder. Revision a5b2b074. It read the change, ran 36 targeted tests, which passed, and wrote its own view and unit tests in a copy. It also had the version before read and keep a stored page. Verdict: hold the change. The engines were not at hand.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. After a forward is stopped, a reload can reach whatever listens at its local port, with the cookies of the host | high | fixed: 2.5. The page ends with its forward, since its scripts can ask at any time |
  | 2. A page that goes to another port by itself opens a forward and counts as the user's word | high | fixed: 2.6 |
  | 3. The control API names the whole address of a page | high | fixed: 1.3 |
  | 4. A page of a host that leads to another site is loaded and then covered by the question | medium | fixed: 2.6. The question belongs to what the pane is about to load |
  | 5. "Try again" repeats the request at every step until an answer comes | medium | fixed: 2.8 |
  | 6. The service takes addresses that no client can read, and the pane stays empty | medium | fixed: 1.3, 2.7 |
  | 7. Another page under the ID of a closed pane leaves the one before it running | medium | fixed: 2.7 |
  | 8. A forward on `::1` loses a name below `localhost` | medium | fixed: 2.1. On an explicit address of the network the name cannot be kept, which the spec says |
  | The engine test counts silence as a refusal, ends at a missing interface and looks for no bridge | remark | fixed: 3.3 |

  - Found while correcting: a page lost its state with each new connection to its host, since its pane is unknown for a moment (2.7). WebView2 requests an address while the app still decides about it, so that a refused one on the user's computer got a request with cookies (3.3).
  - Recheck (2026-12-25): the same reviewer, on the corrections after a rebase onto `main` (765646f9..6f9569c8). 32 targeted tests passed, and it reproduced its findings in a copy. Refused requests, the click that counts as a word and the control API are fixed. Verdict: hold the change.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. A word outlives a stopped forward when the last page of its port was closed before | high | fixed by a change of the design: the word belongs to the forward and not to a pane (2.5) |
  | 2. A page that makes its address longer than 16 KB outlives its forward | high | fixed: only an address that is clearly elsewhere lets a page stay (2.5) |
  | 3. A page whose Screen is gone stays as long as another Screen is still to come, and one whose name another pane has got runs on while nobody looks | medium | fixed: a page remembers its Screen, and hidden ones are compared as well (2.7) |
  | 4. The service takes a few addresses that no client reads, such as `http://xn--a.localhost/` | low | accepted: the pane names the address and says that it is none |

  - Second recheck (2026-12-25): the same reviewer, on those corrections after another rebase (d0578a51). 29 targeted tests passed, and it reproduced its findings. Verdict: hold the change. The first two have one cause: the window concluded from one list of forwards after another and from the address that the engine names. So the design was changed instead of the patch before.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. The stop of a forward can be missed between two lists, or count twice in two windows, so that a program opens a forward without the user | high | fixed by the change of the design: each forward has a name, and the word belongs to it (1.4, 2.5) |
  | 2. An engine that tells late where it is leaves a page running through a stopped forward | high | fixed by it: a page ends with each forward that it may have come through (2.5) |
  | 3. A page out of view runs on under the ID of a closed pane that another one has got | medium | fixed: 2.7 |

  - Third recheck (2026-12-25): the same reviewer, on the changed design (d0578a51..4626b2c4). 25 targeted tests passed. The names of the forwards and the ends of the pages are right. Its findings concern the user's word, which a pane still kept until there was a forward.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. A pane out of view keeps the word when its forward ends before the page is loaded, and uses it for the next forward | high | fixed by a change of the design: the word counts at the click and for one forward, and no pane keeps it (2.5) |
  | 2. The word for a page whose pane is closed before anybody has seen it goes to the next pane of that server | high | the same |
  | 3. Back from a page that waits for its forward takes the word along to the page before | medium | the same |

  - Last recheck (2026-12-25): the same reviewer, on the user's word only (38fccb5e..79d708a7). 40 targeted tests and four of its six own probes passed. Its earlier sequences and a variant of each load nothing and open no forward any more. Verdict: nothing serious is left.

  | Finding | Severity | Decision |
  | --- | --- | --- |
  | 1. A click on a page while its port's saved entry is being removed or saved goes nowhere, and the pane says that the forward has ended | medium | fixed: the forward is opened after that action |
  | 2. A page that is opened while another request for its port remembers the forward, and only that fails, says for a moment that the host cannot be reached | low | fixed: the forward counts as soon as it is there |

  - Every rule for the user's word and for the end of a page was broken on purpose, once each. The tests notice all of them; cases that none had noticed got one.

- [ ] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
