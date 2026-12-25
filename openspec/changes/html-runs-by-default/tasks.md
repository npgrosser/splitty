# Tasks

## 1. Settings

- [x] 1.1 `splitty-core`: `viewer.runHtml` in the configuration. Unit in `config/settings.rs`: `test_viewer_settings_roundtrip`.
- [x] 1.2 `splitty-client-core`: the field, and a service without it. Unit: the tests of `settings.rs` and `local_service/zoom_tests/settings_tests.rs` extended.
- [x] 1.3 Settings window: the switch, not without an engine. Unit: `a_system_without_an_engine_offers_nothing_for_it`.

## 2. Running documents

- [x] 2.1 A document runs when it is first in sight, without the keyboard, and once for each document in a pane. View tests in `viewer/running/tests.rs` for every scenario of "Running A Document".
- [x] 2.2 The rendered view stays until the engine has painted: `Report::Loaded` and the first paint on Windows. View: with the engine that only notes what it is told, also for a document that never paints.
- [x] 2.3 The limit of eight, and which one makes room. View, in the same file.
- [x] 2.4 Whole versions only, and a read that a write interrupts. View, in the same file.

## 3. Comments

- [x] 3.1 Comments and a waiting review cover the page, "Show page" leads back, and the keyboard goes back to the pane that has the focus. View, in the same file.
- [x] 3.2 A passage of the rendered view gets its place in the source. Unit: `annotations/html.rs`; view: `a_passage_of_a_rendered_html_file_is_found_in_its_source`.

## 4. What the reviews found

- [x] 4.1 A change of a setting counts from the click until settings from after it are there; "off" for HTML files does so in every window of the app, whatever the answer. View: `a_document_stays_off_from_the_click_on`, `html_files_that_were_turned_off_run_in_no_window` with two windows and each outcome; unit: `off_holds_until_later_settings_say_on`; the settings tests for a lost answer extended.
- [x] 4.2 A new window starts with the latest state, also with what came behind another update. View: `a_new_window_starts_with_the_latest_of_what_every_window_shows`.
- [x] 4.3 Passages only where the place in the source is certain. Unit: `a_document_with_unusual_parts_has_no_passages`, `a_passage_that_cannot_be_told_has_no_place`; view: `a_passage_of_a_rendered_html_file_is_found_in_its_source` with what the rendering really shows.
- [x] 4.4 What a pane runs belongs to its file, content that is no text ends a document only once it rests, and a review keeps its cover. View tests in `viewer/running/tests.rs`; `a_document_outlasts_the_loss_of_its_host` with a document that runs.

- [x] 4.5 The service changes its stored settings one after the other. Two changes at once could undo or fail each other, which 4.1 cannot make up for. A change that waits for the storage holds up nothing else, and goes on to its end without its caller. In-process: `changes_of_the_settings_at_the_same_time_are_all_kept`.

## 5. Documents

- [x] 5.1 `docs/files-and-editors.md`, `docs/guide.md`, `docs/architecture.md`, `docs/native-ui-handoff.md`, `SECURITY.md`, the agent guide, `architecture/gpui.c4`, `openspec/open-decisions.md` (HRD-1 to HRD-4 and HRD-7, VSH-1), `docs/issues/openspec-baseline-findings.md`, `roadmap/README.md`.

## 6. Trial and checks

- [x] 6.1 Trial in the real window on Windows with the service in WSL:
  - `splitty open --split report.html` showed the rendered report, then the running one, without a gap: 0.85 s for the first engine start, 0.2 s for a further one. The first version of the change had a gap of a quarter of a second, which led to the paint signal (2.2).
  - 252 characters typed into a terminal while three documents opened, one of which takes the focus every 20 ms: all of them arrived.
  - A counter clicked twice, Comments, a passage selected and commented, "Show page": the counter still stood at two. Selecting a passage had never worked in a rendered HTML file, which led to 3.2. After the click on Comments the keyboard was nowhere, which led to the last part of 3.1.
  - `splitty review` on a running document: the rendered view with "Show page".
  - A file written in ten steps a tenth of a second apart: the old page, then the whole new one.
  - Eleven documents opened one after the other: eight engine processes of 20 MB, and 50 MB for one with 4 MB of data.
  - `viewer.runHtml` turned off ended the document, and on ran it again once the Settings were closed.
  - After the review, on the state with it: "Run HTML files" turned off and straight back to the pane, filmed with 50 ms between the pictures: the page did not appear in any of them. A review that began during Comments kept the rendered view after Comments was closed. A document of a host, clicked twice, stood at two after the connection to its host had been cut and was back.
  - After the third review, "Run HTML files" off and straight back once more: the page in none of the 21 pictures, and it ran again after "on". Two windows were tried only in the view tests.
- [x] 6.2 Engine test on Windows (`cargo test -p splitty-gpui --test web_view`) with the hostile document, and the type check for macOS. On macOS nothing of this change has run yet; CI runs the engine test there.
- [x] 6.3 Break the rules of 2, 3 and 4 on purpose, one at a time: 19 rules and the keyboard after Comments. After the review: the 24 rules of the corrections, three of which were noticed by no test at first and are now. After the second review: ten changes, two of them noticed by no test at first and now. After the third one: eleven, each found by a test. Of the first ones, nine were noticed by no test at first. Eight of them have a test now, and the ninth was a condition that another rule made redundant and is gone.
- [ ] 6.4 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  First review by a reviewer of another model family who had built nothing of it. It ran 72 existing tests, which passed, and 17 view probes of its own. Verdict: fail. Second one, of the corrections: the original probes pass, and variations of them found more. Verdict: fail. Third one: the findings of the second are fixed, and it found two more. Verdict: fail. Every finding was checked against the code and is right. What they found about a lasting permission for the pages of a host is not listed here: that is no longer a part of this change.

  | Review | Finding | Decision |
  | --- | --- | --- |
  | 1 | Blocker: a confirmed "off" counted for nothing until the settings had been read again | fixed for every setting (4.1) |
  | 1 | Blocker: a passage could point to a wrong line of the source | a passage only where the source has the same text as the rendering (4.3) |
  | 1 | Bytes of one file ran under the name of the next; a review during Comments lost its cover; a version that cannot be shown used up the automatic start | fixed (4.4) |
  | 1 | The half second counted from the read, not from the arrival, and the five seconds promised more than the code did | fixed, and the spec promises what the code does (`a_document_shows_whole_versions_only`) |
  | 1 | Contradictions between documents, specs and code | corrected |
  | 2 | Blocker: a window that opens later could start with old settings for good | older than this change; fixed for all that every window shows, in a commit of its own (4.2) |
  | 2 | Blocker: "off" with a lost confirmation ended when the service had been asked again, before its settings had arrived | fixed (4.1) |
  | 2 | Blocker: a caption that the rendering leaves out and a script that it shows made the texts equal by chance | no passages in a document with text that the rendering may show and the source reading leaves out (4.3) |
  | 3 | Blocker: a window that opened between "off" and the next settings ran a file, since the choice belonged to the first window | "off" belongs to the app (4.1) |
  | 3 | A change of the settings that waited for the storage could hold up the whole service together with another one | changes run beside the workers of the service, in the same order (4.5) |
  | 4 | A window that closed while its switch was pressed: its change was refused, nobody took the answer, and "off" held until the next connection | the answer counts also without its window (`html_files_that_were_turned_off_run_in_no_window`) |

  Fourth one, of the third corrections only: both hold in the original probes and 15 variations, no blocker, and the finding above. The reviewer's own probe for it passes with the correction.
- [ ] 6.5 After the recheck (they passed on the state that goes into it): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p splitty-gpui --features ui-test-support`, `openspec validate --specs`.
