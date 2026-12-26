# Tasks

## 1. The end reaches every window

- [x] 1.1 A window's model after the end of the service: no source is ready, every host is offline and cannot be tried again, and another Screen or tab can still be looked at. Unit test `the_pictures_of_every_source_outlast_the_service`.
- [x] 1.2 The worker goes on after the end: it says so at once beside its queues, tells every window, ends the forwards, takes back open SSH questions, brings another Screen or tab to the front and refuses the rest, also a window that opens late. In-process test `windows_can_be_looked_through_once_their_service_has_ended`, unit test `a_way_lasts_until_the_service_tells_of_its_end_or_ends_itself`.
- [x] 1.3 The news of a start that failed waits for room in the window's queue, and no longer than until the application ends. In-process test `a_failure_waits_for_a_window_that_is_behind`, which failed before.

## 2. What a window says

- [x] 2.1 The sign with the reason over a local Screen, over the Screen of a host and over a window without Screens; dimmed terminals, no input. The status line no longer repeats it. View test `the_end_of_the_own_service_is_told_over_every_screen`.
- [x] 2.2 Chats of the own machine and of a host are offline after the end. The helper ends, and none is started, also where the windows hear of the end late. View tests beside `no_helper_is_started_for_a_service_that_has_ended`.
- [x] 2.3 A window closes and the application quits without a question once nobody is left to answer it. View tests, extending `quit_closes_the_window_after_its_assessment`, and `one_of_two_windows_closes_at_once_when_the_service_has_ended`, `a_close_that_the_service_no_longer_assesses_needs_no_question`, `a_window_closes_when_the_service_ends_before_it_has_answered`.
- [x] 2.4 A page that came through a forward ends, and dialogs and panels that need the service close. View tests `a_page_ends_with_the_service_of_its_forward`, `what_needs_the_own_service_goes_with_it`.

## 3. Starting again

- [x] 3.1 The options of the new instance: the same ones without `--resume-desktop` and its value. The command per platform, with the application bundle on macOS. Unit tests in `startup.rs`.
- [x] 3.2 The offer in the sign and on the page of a failed start: one start for all windows, the old application ends after it, and a failure leaves the window as it was and says why. View tests `the_application_starts_again_from_the_sign`, `the_application_starts_again_once_for_all_of_its_windows` and the one of the page, also with a workspace that is still empty.

## 4. Documents

- [x] 4.1 `docs/architecture.md`, `docs/native-ui-handoff.md`, `docs/desktop-handoff.md`, the provisional decisions with NSP-1 replaced, and the backlog.

## 5. Trials

- [x] 5.1 Linux: a window with a kept Screen, a private one and the Screen of an SSH host. End the service, start again from the sign, and check what returns and that the old process is gone. Test homes and processes only.
  - The link to the service cut: the sign after about 0.1 s, another Screen can be looked at, nothing that is typed arrives. After the click the old process was gone within 0.6 s, and the new one showed the kept Screen with its running shell and the host with its Screen.
  - The service itself ended: the kept Screen is gone, the host returns.
  - A click 0.35 s after the loss, while two terminals that were not kept ignored their hangup: the kept Screen returned as well.
- [x] 5.2 Windows: the same with the service in WSL, and a start that failed.
  - `wsl.exe` ended: the sign, then the kept Screen with the same shell in a new process, and the old process gone.
  - The service in WSL ended and its program missing: the page of the failed start with the reason. "Try again" with the program back opened a workspace.

## 6. Review

- [x] 6.1 Independent review of the integrated change by a non-builder from a different model family. Record the independent probe, result and lead decisions, then recheck confirmed blockers.
  - Reviewer: `gpt-6.3-astra` (high), read only, with probes in the tests that it put back. Reviewed c41f5faf, rechecked 044b31f2.
  - Eight findings, seven of them shown with probes, all accepted. A web page could load again through a forward that had ended. A chat helper could start WSL again where the windows heard of the end late. Two windows started two applications, and a window that closed kept the old one from ending. A close that waited for its assessment still asked. A start that failed after the first, still empty workspace offered nothing. A window that opened late stayed empty. A template dialog waited for good. The specification promised the same WSL target where the options name none.
  - The recheck found the eight gone but for one remainder and named two more cases, all shown and corrected: an open question whose answer no longer counted once the clean-up was done, a failed start that only a closed window heard of, and a form for hosts that could not be opened again.
  - Each correction was taken out once more, and a test noticed it every time.

## 7. Before the merge

- [x] 7.1 Full check as in AGENTS.md, with the view tests, and `openspec validate --specs`. The registry tests of `splitty-remote` first refused a checkout that its group may write to, and passed once it was not.
